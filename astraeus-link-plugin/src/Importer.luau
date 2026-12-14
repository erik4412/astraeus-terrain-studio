--!nonstrict
-- Writes a planned Link package into workspace.Terrain chunk by chunk with Terrain:WriteVoxels, inside one
-- ChangeHistoryService recording. Cancel or an error cancels the recording, which reverts every chunk written so far.
local ChangeHistoryService = game:GetService("ChangeHistoryService")
local LinkPackage = require(script.Parent.LinkPackage)
local Voxels = require(script.Parent.Voxels)

local I = {}
I.CANCELLED = "ASTRAEUS_LINK_CANCELLED"
I.FRAME_BUDGET = 1 / 30 -- seconds of work between yields, so Studio keeps drawing

I.MARKER_FOLDER = "AstraeusMarkers"

-- One anchored, non-colliding Part per marker in Workspace/AstraeusMarkers, keyed by the AstraeusMarkerId attribute:
-- a reimport moves and renames the existing part instead of adding a second one. Plain data, no scripts.
function I.placeMarkers(pkg: LinkPackage.Package, plan: Voxels.Plan): number
	if #pkg.markers == 0 then return 0 end
	local folder = workspace:FindFirstChild(I.MARKER_FOLDER)
	if not folder then
		folder = Instance.new("Folder")
		folder.Name = I.MARKER_FOLDER
		folder.Parent = workspace
	end
	local existing = {}
	for _, ch in folder:GetChildren() do
		local id = ch:GetAttribute("AstraeusMarkerId")
		if type(id) == "string" and ch:IsA("BasePart") then existing[id] = ch end
	end
	local function world(p)
		return Vector3.new(p[1] + plan.deltaX, plan.originY + p[2], p[3] + plan.deltaZ)
	end
	for _, mk in pkg.markers do
		local part = existing[mk.uuid] or Instance.new("Part")
		part.Name = mk.name
		part.Anchored, part.CanCollide, part.CanTouch = true, false, false
		part.Color = LinkPackage.MARKER_COLORS[mk.kind]
		part.Material = Enum.Material.Neon
		part.Transparency = 0.3
		local a = world(mk.position)
		if mk.span then
			-- Span: a translucent box along start -> end. Bridge: the clearance below the deck line; tunnel: the
			-- interior above the road line.
			local s = mk.span
			local b = world(s.finish)
			local flat = Vector3.new(b.X - a.X, 0, b.Z - a.Z)
			if flat.Magnitude < 0.01 then b = a + Vector3.new(0, 0, 1) end -- vertical or zero-length: lookAt would be undefined
			local length = math.max((b - a).Magnitude, 1)
			local up = if mk.kind == "bridge" then -s.height / 2 else s.height / 2
			part.Size = Vector3.new(s.width, s.height, length)
			part.CFrame = CFrame.lookAt((a + b) / 2, b) * CFrame.new(0, up, 0)
			part.Transparency = 0.6
			part:SetAttribute("AstraeusSpanWidth", s.width)
			part:SetAttribute("AstraeusSpanHeight", s.height)
			part:SetAttribute("AstraeusSpline", s.spline)
		else
			part.Size = Vector3.new(4, 1, 4)
			part.CFrame = CFrame.new(a + Vector3.new(0, 0.5, 0))
		end
		part:SetAttribute("AstraeusMarkerId", mk.uuid)
		part:SetAttribute("AstraeusMarkerKind", mk.kind)
		part.Parent = folder
	end
	return #pkg.markers
end

-- Custom materials (F68): terrain material colours, then one MaterialVariant per textured slot in MaterialService
-- (reused by base + name) set as that base material's override. Plain data checked by LinkPackage; nothing executes.
-- Note: a base-material override affects every use of that material in the place, parts included.
function I.applyMaterials(pkg: LinkPackage.Package): number
	local mv = pkg.materials
	if not mv then return 0 end
	local MaterialService = game:GetService("MaterialService")
	local terrain = workspace.Terrain
	for _, c in mv.colors do
		pcall(terrain.SetMaterialColor, terrain, c.material, c.color) -- Studio refuses non-terrain materials
	end
	for _, v in mv.variants do
		local ok, found = pcall(MaterialService.GetMaterialVariant, MaterialService, v.base, v.name)
		local variant = if ok and typeof(found) == "Instance" then found else Instance.new("MaterialVariant")
		variant.Name = v.name
		variant.BaseMaterial = v.base
		for _, prop in LinkPackage.MAP_PROPERTIES do
			local id = v.maps[prop] or "" -- a map removed in the app is cleared here too
			if not pcall(function() (variant :: any)[prop] = id end) then
				pcall(function() (variant :: any)[prop .. "Content"] = if id == "" then Content.none else Content.fromUri(id) end)
			end
		end
		if not variant.Parent then variant.Parent = MaterialService end
		pcall(MaterialService.SetBaseMaterialOverride, MaterialService, v.base, v.name)
	end
	return #mv.colors + #mv.variants
end

I.SCATTER_FOLDER = "AstraeusScatter"

local function safeName(s: string): string
	return (string.gsub(s, "[%c/\\]", " "))
end

-- Clones the user's template per category at every scatter point (F6), in Workspace/AstraeusScatter/<category>.
-- templates: category name -> Model or BasePart chosen by the user in Studio; categories without one are skipped.
-- The previous placements of a category in this folder are detached first (undoable), so a reimport replaces them.
-- Returns the number of clones. Yields through tick(); errors with CANCELLED when stopped.
-- `cleared` is shared by every file of one import, so the tiles of a tiled export do not clear each other.
function I.placeScatter(pkg: LinkPackage.Package, plan: Voxels.Plan, templates: { [string]: Instance }, cleared: { [Instance]: boolean }, tick: (number) -> ()): number
	local sc = pkg.scatter
	if not sc then return 0 end
	local root = workspace:FindFirstChild(I.SCATTER_FOLDER)
	if not root then
		root = Instance.new("Folder")
		root.Name = I.SCATTER_FOLDER
		root.Parent = workspace
	end
	local folders = {}
	local placed = 0
	for k = 0, sc.count - 1 do
		local x, y, z, yaw, scale, cat = LinkPackage.scatterPoint(pkg, k)
		local name = sc.categories[cat]
		local template = name and templates[name]
		if template and x == x and y == y and z == z and scale > 0 and scale < 1000 then
			local folder = folders[name]
			if not folder then
				folder = root:FindFirstChild(safeName(name))
				if not folder then
					folder = Instance.new("Folder")
					folder.Name = safeName(name)
					folder.Parent = root
				end
				if not cleared[folder] then
					for _, old in folder:GetChildren() do old.Parent = nil end -- detach, not Destroy: undo restores them
					cleared[folder] = true
				end
				folders[name] = folder
			end
			local cf = CFrame.new(x + plan.deltaX, plan.originY + y, z + plan.deltaZ) * CFrame.Angles(0, math.rad(yaw), 0)
			local c = template:Clone()
			if c:IsA("Model") then
				c:PivotTo(cf)
				if scale ~= 1 then c:ScaleTo(c:GetScale() * scale) end
			elseif c:IsA("BasePart") then
				c.Size *= scale
				c.CFrame = cf * CFrame.new(0, c.Size.Y / 2, 0)
			end
			c.Parent = folder
			placed += 1
		end
		tick(k + 1)
	end
	return placed
end

-- items: { { pkg = Package, plan = Plan } } written in order (one file, or the tiles of a tiled export).
-- onProgress(fraction, text); shouldStop() -> true cancels; templates: scatter category -> Instance (may be empty).
-- Returns (true, nil), (false, "cancelled") or (false, message).
function I.run(items: { { pkg: LinkPackage.Package, plan: Voxels.Plan } }, onProgress: (number, string) -> (), shouldStop: () -> boolean, templates: { [string]: Instance }?): (boolean, string?)
	local recording = ChangeHistoryService:TryBeginRecording("Import Astraeus Link terrain")
	if not recording then
		return false, "Studio is busy recording another change; try again in a moment."
	end
	local terrain = workspace.Terrain
	-- Work units: one per terrain chunk, one per 200 scatter points (when a template is assigned at all).
	local useScatter = templates ~= nil and next(templates) ~= nil
	local total = 0
	for _, it in items do
		total += it.plan.chunks
		if useScatter and it.pkg.scatter then total += it.pkg.scatter.count / 200 end
	end
	local ok, err = pcall(function()
		local done, t = 0, os.clock()
		local function step(units: number, text: string)
			done += units
			if os.clock() - t > I.FRAME_BUDGET then
				if shouldStop() then error(I.CANCELLED, 0) end
				onProgress(math.min(done / total, 1), text)
				task.wait()
				t = os.clock()
			end
		end
		local cleared = {}
		for n, it in items do
			local pkg, plan = it.pkg, it.plan
			local file = if #items > 1 then string.format("file %d of %d, ", n, #items) else ""
			for cz = 0, plan.chunksZ - 1 do
				for cx = 0, plan.chunksX - 1 do
					if shouldStop() then error(I.CANCELLED, 0) end
					local region, mats, occ = Voxels.chunk(pkg, plan, cx, cz)
					terrain:WriteVoxels(region, Voxels.VOXEL, mats, occ)
					step(1, string.format("Writing terrain: %schunk %d", file, cx + cz * plan.chunksX + 1))
				end
			end
			I.placeMarkers(pkg, plan)
			I.applyMaterials(pkg)
			if useScatter then
				local last = 0
				I.placeScatter(pkg, plan, templates :: any, cleared, function(k)
					step((k - last) / 200, string.format("Placing plants and props: %s%d of %d", file, k, pkg.scatter.count))
					last = k
				end)
			end
		end
		onProgress(1, "Finishing…")
	end)
	ChangeHistoryService:FinishRecording(recording, if ok then Enum.FinishRecordingOperation.Commit else Enum.FinishRecordingOperation.Cancel)
	if ok then return true, nil end
	return false, if err == I.CANCELLED then "cancelled" else tostring(err)
end

return I
