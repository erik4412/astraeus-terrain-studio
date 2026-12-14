--!nonstrict
-- Pure-logic spec for Astraeus Link (parser, region plan, sampling, occupancy, chunk arrays). Writes nothing.
-- Build with `build.ps1 -Spec`, insert AstraeusLinkSpec.rbxmx anywhere (or keep it parentless), then:
--   print(require(<AstraeusLinkSpec>)())
local Http = game:GetService("HttpService")
local LinkPackage = require(script.LinkPackage)
local Voxels = require(script.Voxels)

local function build(o)
	local cols, rows, sp = o.cols or 40, o.rows or 24, o.spacing or 4
	local cells = cols * rows
	local hb, mb = buffer.create(cells * 4), buffer.create(cells)
	for j = 0, rows - 1 do
		for i = 0, cols - 1 do
			buffer.writef32(hb, (j * cols + i) * 4, o.height(i, j))
			buffer.writeu8(mb, j * cols + i, o.mat(i, j))
		end
	end
	local origin = o.origin or { -80, 10, -48 }
	local manifest = {
		format = "worldforger-world-package",
		schema = { 1, 2 },
		project = { id = "0123456789abcdef0123456789abcdef", name = "Spec", export_revision = 1 },
		generator = { name = "spec", version = "0" },
		world = { units = "studs", origin = origin, footprint = { cols * sp, rows * sp }, samples = { cols, rows }, sample_spacing = sp, elevation_range = o.range or { 8, 40 } },
		payloads = {
			{ id = "terrain.height", kind = "terrain.heightfield", dims = { cols, rows }, offset = 0, length = cells * 4, crc32 = LinkPackage.crc32(hb, 0, cells * 4), required = true },
			{ id = "terrain.materials", kind = "terrain.materials", dims = { cols, rows }, offset = cells * 4, length = cells, crc32 = LinkPackage.crc32(mb, 0, cells), required = true, extra = { palette = o.palette or { "Grass", "Sand", "Rock", "Snow" } } },
		},
		components = o.components or {},
	}
	local sbytes = ""
	if o.scatter then -- { categories = {...}, points = { {x, y, z, yaw, scale, category0} } }
		local n = #o.scatter.points
		local sb = buffer.create(n * 24)
		for k, p in o.scatter.points do
			for f = 1, 5 do buffer.writef32(sb, (k - 1) * 24 + (f - 1) * 4, p[f]) end
			buffer.writeu32(sb, (k - 1) * 24 + 20, p[6])
		end
		sbytes = buffer.tostring(sb)
		table.insert(manifest.payloads, { id = "scatter.points", kind = "scatter.points", dims = { n, 1 }, offset = cells * 5, length = n * 24,
			crc32 = LinkPackage.crc32(sb, 0, n * 24), required = false, extra = { categories = o.scatter.categories } })
	end
	if o.mutate then o.mutate(manifest) end
	local json = Http:JSONEncode(manifest)
	local head = buffer.create(32)
	buffer.writestring(head, 0, "WFGWORLD")
	buffer.writeu32(head, 8, 1)
	buffer.writeu32(head, 12, 32)
	buffer.writeu32(head, 16, #json)
	buffer.writeu32(head, 20, 0)
	buffer.writeu32(head, 24, LinkPackage.crc32(buffer.fromstring(json), 0, #json))
	buffer.writeu32(head, 28, 0)
	return buffer.tostring(head) .. json .. buffer.tostring(hb) .. buffer.tostring(mb) .. sbytes .. (o.tail or "")
end

-- TEST-020-like: base 8 studs, a 40-stud pillar at sample (2, 5), quadrant materials.
local function asym(extra)
	local o = {
		height = function(i, j) return if i == 2 and j == 5 then 40 else 8 end,
		mat = function(i, j) return (if i >= 20 then 1 else 0) + (if j >= 12 then 2 else 0) end,
	}
	for k, v in extra or {} do o[k] = v end
	return build(o)
end

return function()
	local passed, failures = 0, {}
	local function check(name, ok, detail)
		if ok then passed += 1 else table.insert(failures, name .. (if detail then ": " .. tostring(detail) else "")) end
	end
	local function near(a, b) return math.abs(a - b) < 1e-6 end

	local pkg, err = LinkPackage.parse(asym())
	check("parse asym", pkg ~= nil, err)
	if not pkg then return "FAILED: " .. tostring(err) end
	check("pillar height", LinkPackage.height(pkg, 2, 5) == 40)
	check("quadrant materials", LinkPackage.material(pkg, 0, 0) == Enum.Material.Grass and LinkPackage.material(pkg, 39, 0) == Enum.Material.Sand
		and LinkPackage.material(pkg, 0, 23) == Enum.Material.Rock and LinkPackage.material(pkg, 39, 23) == Enum.Material.Snow)

	-- Plan at the package origin: sample-exact, region from align(10 + 8 - 8) to ceil((10 + 40 + 4) / 4) * 4.
	local plan = Voxels.plan(pkg)
	check("plan grid", plan.x0 == -80 and plan.z0 == -48 and plan.columns == 40 and plan.rows == 24 and plan.aligned, plan.x0 .. "," .. plan.z0)
	check("plan vertical", plan.floorY == 8 and plan.topY == 56 and plan.layers == 12, plan.floorY .. ".." .. plan.topY)
	check("chunk count", plan.chunks == math.ceil(40 / plan.chunk) * math.ceil(24 / plan.chunk))

	-- Section 2.1 sampling: sample centres are exact; halfway between the pillar and its neighbour is the mean.
	check("bilinear at sample centre", near(Voxels.sampleBilinear(pkg, -80 + 2.5 * 4, -48 + 5.5 * 4), 40))
	check("bilinear between samples", near(Voxels.sampleBilinear(pkg, -80 + 3 * 4, -48 + 5.5 * 4), 24))
	check("bilinear clamps outside", near(Voxels.sampleBilinear(pkg, -1000, -1000), 8))
	check("nearest material", Voxels.materialAt(pkg, -80 + 20 * 4 + 0.1, -48) == Enum.Material.Sand)

	-- Occupancy (AstraeusWater.solidOccupancy).
	check("occupancy above surface", Voxels.solidOccupancy(10, 8, 10, 10, 10, 10) == 0)
	check("occupancy flat half", near(Voxels.solidOccupancy(12, 8, 12, 12, 12, 12), 0.5))
	check("occupancy buried", Voxels.solidOccupancy(30, 8, 30, 30, 30, 30) == 1)
	check("occupancy tiny is zero", Voxels.solidOccupancy(10.001, 8, 10.001, 10.001, 10.001, 10.001) == 0)
	check("occupancy toward a low neighbour", near(Voxels.solidOccupancy(20, 12, 8, 20, 20, 20), math.min(6 * 3 / (4 * 9), 1)))

	-- Chunk arrays: shape, region, pillar column voxels (vy 8..44 solid, 10 voxels) vs flat (vy 8, 12: 2 voxels).
	local function solidCount(mats, x, z)
		local n = 0
		for v = 1, #mats[x] do
			if mats[x][v][z] ~= Enum.Material.Air then n += 1 end
		end
		return n
	end
	local region, mats, occ = Voxels.chunk(pkg, plan, 0, 0)
	local cw, ch = math.min(plan.chunk, 40), math.min(plan.chunk, 24)
	check("chunk shape", #mats == cw and #mats[1] == plan.layers and #mats[1][1] == ch and #occ == cw)
	check("chunk region", region.Size == Vector3.new(cw * 4, plan.layers * 4, ch * 4) and region.CFrame.Position == Vector3.new(-80 + cw * 2, 8 + plan.layers * 2, -48 + ch * 2), tostring(region.Size))
	check("pillar column", solidCount(mats, 3, 6) == 10, solidCount(mats, 3, 6))
	check("flat column", solidCount(mats, 10, 10) == 2 and occ[10][2][10] == 1 and mats[10][1][10] == Enum.Material.Grass, solidCount(mats, 10, 10))

	-- Moved import (TEST-020 offset +100, 0, -60): same voxels, shifted columns.
	local moved = Voxels.plan(pkg, { 20, 10, -108 })
	local _, mm = Voxels.chunk(pkg, moved, 0, 0)
	check("moved plan", moved.x0 == 20 and moved.z0 == -108 and moved.aligned and moved.deltaX == 100)
	check("moved pillar", solidCount(mm, 3, 6) == 10 and solidCount(mm, 4, 6) == 2)

	-- Off the voxel grid: 2-stud spacing and a non-multiple-of-4 origin are snapped and flagged.
	local fine = LinkPackage.parse(asym({ spacing = 2, origin = { -81, 10, -48 } }))
	local fp = fine and Voxels.plan(fine)
	check("unaligned flagged", fp ~= nil and not fp.aligned and fp.x0 == -84 and fp.columns == math.ceil((-81 + 80 - -84) / 4))

	-- Full packages: components are counted, not imported; unknown palette names fall back to Grass.
	local full = LinkPackage.parse(asym({ components = { { id = "water:level", type = "water.level", version = 1 } }, palette = { "Grass", "NotAMaterial", "Rock", "Snow" } }))
	check("components ignored", full ~= nil and full.ignored == 1)
	check("unknown material is Grass", full ~= nil and LinkPackage.material(full, 39, 0) == Enum.Material.Grass)

	-- Markers: valid ones are kept as data, malformed ones are skipped and counted as ignored.
	local withMarkers = LinkPackage.parse(asym({ components = {
		{ id = "marker:a1", type = "marker.point", version = 1, name = "Spawn\n1", params = { uuid = "a1", kind = "spawn", position = { -70, 30, -26 } } },
		{ id = "marker:zz", type = "marker.point", version = 1, name = "Bad", params = { uuid = "b2", kind = "spawn", position = { 0, 0, 0 } } },
		{ id = "marker:c3", type = "marker.point", version = 1, name = "Odd", params = { uuid = "c3", kind = "castle", position = { 0, 0, 0 } } },
	} }))
	check("markers parsed", withMarkers ~= nil and #withMarkers.markers == 1 and withMarkers.ignored == 2)
	local withSpan = LinkPackage.parse(asym({ components = {
		{ id = "marker:s1", type = "marker.span", version = 1, name = "Bridge 1", params = { uuid = "s1", kind = "bridge", position = { -70, 30, -26 }, ["end"] = { -30, 30, -26 }, width = 14, height = 12, spline = "road" } },
		{ id = "marker:s2", type = "marker.span", version = 1, name = "Spawn as span", params = { uuid = "s2", kind = "spawn", position = { 0, 0, 0 }, ["end"] = { 9, 0, 0 }, width = 4, height = 4 } },
		{ id = "marker:s3", type = "marker.point", version = 1, name = "Tunnel as point", params = { uuid = "s3", kind = "tunnel", position = { 0, 0, 0 } } },
	} }))
	check("span parsed, wrong kinds skipped", withSpan ~= nil and #withSpan.markers == 1 and withSpan.ignored == 2)
	check("span fields", withSpan ~= nil and withSpan.markers[1].span ~= nil and withSpan.markers[1].span.finish[1] == -30 and withSpan.markers[1].span.width == 14 and withSpan.markers[1].span.spline == "road")
	check("marker fields", withMarkers ~= nil and withMarkers.markers[1].name == "Spawn 1" and withMarkers.markers[1].kind == "spawn" and withMarkers.markers[1].position[2] == 30)

	-- Scatter points (F6): read back exactly; a wrong length is rejected.
	local sc = { categories = { "Trees / Oak", "Rocks / Boulder" }, points = { { -70, 8, -26, 90, 1.5, 0 }, { -60, 8, -20, 0, 1, 1 } } }
	local withScatter = LinkPackage.parse(asym({ scatter = sc }))
	check("scatter parsed", withScatter ~= nil and withScatter.scatter ~= nil and withScatter.scatter.count == 2)
	if withScatter and withScatter.scatter then
		local x, y, z, yaw, scale, cat = LinkPackage.scatterPoint(withScatter, 0)
		check("scatter record", x == -70 and y == 8 and z == -26 and yaw == 90 and scale == 1.5 and cat == 1)
		check("scatter category", withScatter.scatter.categories[select(6, LinkPackage.scatterPoint(withScatter, 1))] == "Rocks / Boulder")
	end
	check("rejects scatter length", LinkPackage.parse(asym({ scatter = sc, mutate = function(m) m.payloads[3].dims = { 3, 1 } end })) == nil)

	-- Custom materials (F68): colours and textured slots kept as data; bad names, colours and asset ids are dropped.
	local withMats = LinkPackage.parse(asym({ components = {
		{ id = "roblox:material_variants", type = "roblox.material_variants", version = 1, name = "Custom materials", params = {
			colors = { Grass = { 0.1, 0.6, 2 }, NotAMaterial = { 0, 0, 0 }, Rock = "red" },
			slots = {
				{ name = "Moss/1", base = "Grass", color = { 0.1, 0.6, 0.2 }, color_map = "rbxassetid://123", normal_map = "http://evil", roughness_map = nil },
				{ name = "Plain", base = "Rock", color = { 0.5, 0.5, 0.5 } },
				{ name = "Bad base", base = "Unobtainium", color_map = "rbxassetid://9" },
			},
		} },
	} }))
	local mats = withMats and withMats.materials
	check("materials parsed", mats ~= nil and #mats.colors == 1 and mats.colors[1].material == Enum.Material.Grass and mats.colors[1].color == Color3.new(0.1, 0.6, 1))
	check("only textured, valid slots become variants", mats ~= nil and #mats.variants == 1 and mats.variants[1].name == "Moss 1" and mats.variants[1].base == Enum.Material.Grass)
	check("asset ids checked", mats ~= nil and mats.variants[1] ~= nil and mats.variants[1].maps.ColorMap == "rbxassetid://123" and mats.variants[1].maps.NormalMap == nil)
	check("materials not counted as ignored", withMats ~= nil and withMats.ignored == 0)

	-- Rejections (nothing is returned, a message is).
	local good = asym()
	local function rejects(name, bytes)
		local p, e = LinkPackage.parse(bytes)
		check("rejects " .. name, p == nil and type(e) == "string", e)
	end
	rejects("bad magic", "XFGWORLD" .. string.sub(good, 9))
	rejects("manifest checksum", string.sub(good, 1, 40) .. string.char((string.byte(good, 41) + 1) % 256) .. string.sub(good, 42))
	rejects("payload checksum", string.sub(good, 1, #good - 1) .. string.char((string.byte(good, #good) + 1) % 256))
	rejects("trailing data", asym({ tail = "x" }))
	rejects("truncated", string.sub(good, 1, #good - 1))
	rejects("dims mismatch", asym({ mutate = function(m) m.payloads[2].dims = { 39, 24 } end }))
	rejects("axis above 4096", asym({ mutate = function(m) m.world.samples = { 4097, 24 } end }))
	rejects("overlapping payloads", asym({ mutate = function(m) m.payloads[2].offset = 4 end }))
	rejects("material outside palette", build({ height = function() return 8 end, mat = function() return 4 end }))
	rejects("not a string", nil)

	local summary = string.format("Astraeus Link spec: %d passed, %d failed", passed, #failures)
	if #failures > 0 then summary ..= "\n  " .. table.concat(failures, "\n  ") end
	return summary
end
