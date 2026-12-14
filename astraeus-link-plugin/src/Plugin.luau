--!nonstrict
-- Astraeus Link: imports a Terrain Studio Link package (.astlink, or the terrain of a .wfgworld) into the open place.
-- One undo step, chunked writes with a progress bar and Cancel. Never runs code from the file.
local StudioService = game:GetService("StudioService")
local LinkPackage = require(script.LinkPackage)
local Voxels = require(script.Voxels)
local Importer = require(script.Importer)

local toolbar = plugin:CreateToolbar("Astraeus Link")
local button = toolbar:CreateButton("Import terrain", "Import an Astraeus Terrain Studio Link package", "rbxasset://textures/TerrainTools/terrain.png", "Import terrain")
button.ClickableWhenViewportHidden = true

local widget = plugin:CreateDockWidgetPluginGuiAsync("AstraeusLink",
	DockWidgetPluginGuiInfo.new(Enum.InitialDockState.Float, false, false, 380, 300, 320, 260))
widget.Title = "Astraeus Link"

local theme = settings().Studio.Theme
local function color(c, m) return theme:GetColor(c, m) end

local root = Instance.new("Frame")
root.Size = UDim2.fromScale(1, 1)
root.BorderSizePixel = 0
root.Parent = widget
local pad = Instance.new("UIPadding")
for _, k in { "PaddingTop", "PaddingBottom", "PaddingLeft", "PaddingRight" } do pad[k] = UDim.new(0, 12) end
pad.Parent = root
local list = Instance.new("UIListLayout")
list.Padding = UDim.new(0, 8)
list.SortOrder = Enum.SortOrder.LayoutOrder
list.Parent = root

local order = 0
local function add(inst)
	order += 1
	inst.LayoutOrder = order
	inst.Parent = root
	return inst
end

local function label(height, bold)
	local l = Instance.new("TextLabel")
	l.Size = UDim2.new(1, 0, 0, height)
	l.AutomaticSize = Enum.AutomaticSize.Y
	l.BackgroundTransparency = 1
	l.TextWrapped = true
	l.TextXAlignment = Enum.TextXAlignment.Left
	l.TextYAlignment = Enum.TextYAlignment.Top
	l.Font = if bold then Enum.Font.SourceSansBold else Enum.Font.SourceSans
	l.TextSize = if bold then 18 else 15
	return add(l)
end

local function makeButton(text, primary)
	local b = Instance.new("TextButton")
	b.Size = UDim2.new(1, 0, 0, 32)
	b.Text = text
	b.Font = Enum.Font.SourceSansSemibold
	b.TextSize = 16
	b.AutoButtonColor = true
	b:SetAttribute("Primary", primary == true)
	local c = Instance.new("UICorner")
	c.CornerRadius = UDim.new(0, 4)
	c.Parent = b
	return add(b)
end

local title = label(20, true)
title.Text = "Import a Link package"
local hint = label(18)
hint.Text = "In Astraeus Terrain Studio: Export › Link Package. Then choose the .astlink file here (for a tiled export, select all its tiles)."
local chooseButton = makeButton("Choose file…", false)
local info = label(18)
info.Text = ""
-- Scatter categories (F6): pick one Model or Part per category in the Explorer, then "Use selection".
local scatterList = add(Instance.new("ScrollingFrame"))
scatterList.Size = UDim2.new(1, 0, 0, 0)
scatterList.AutomaticCanvasSize = Enum.AutomaticSize.Y
scatterList.CanvasSize = UDim2.new()
scatterList.ScrollBarThickness = 6
scatterList.BackgroundTransparency = 1
scatterList.BorderSizePixel = 0
scatterList.Visible = false
local scatterLayout = Instance.new("UIListLayout")
scatterLayout.Padding = UDim.new(0, 4)
scatterLayout.Parent = scatterList
local templates = {} -- category name -> Instance chosen by the user
local importButton = makeButton("Import terrain", true)
local bar = add(Instance.new("Frame"))
bar.Size = UDim2.new(1, 0, 0, 10)
bar.BorderSizePixel = 0
bar.Visible = false
local fill = Instance.new("Frame")
fill.Size = UDim2.fromScale(0, 1)
fill.BorderSizePixel = 0
fill.Parent = bar
local cancelButton = makeButton("Cancel", false)
cancelButton.Visible = false
local status = label(18)
status.Text = ""

local function applyTheme()
	local MS = Enum.StudioStyleGuideModifier
	root.BackgroundColor3 = color(Enum.StudioStyleGuideColor.MainBackground)
	for _, l in { title, hint, info, status } do l.TextColor3 = color(Enum.StudioStyleGuideColor.MainText) end
	hint.TextColor3 = color(Enum.StudioStyleGuideColor.DimmedText)
	for _, b in { chooseButton, importButton, cancelButton } do
		local primary = b:GetAttribute("Primary")
		local enabled = b.Active
		local mod = if enabled then MS.Default else MS.Disabled
		b.BackgroundColor3 = color(if primary then Enum.StudioStyleGuideColor.DialogMainButton else Enum.StudioStyleGuideColor.Button, mod)
		b.TextColor3 = color(if primary then Enum.StudioStyleGuideColor.DialogMainButtonText else Enum.StudioStyleGuideColor.ButtonText, mod)
	end
	bar.BackgroundColor3 = color(Enum.StudioStyleGuideColor.InputFieldBackground)
	fill.BackgroundColor3 = color(Enum.StudioStyleGuideColor.DialogMainButton)
end
settings().Studio.ThemeChanged:Connect(applyTheme)

local items = nil -- { { pkg, plan } } in import order, or nil
local busy, importing, stop = false, false, false

local function setEnabled(b, on)
	b.Active, b.AutoButtonColor = on, on
end

local function refresh()
	setEnabled(chooseButton, not busy)
	setEnabled(importButton, not busy and items ~= nil)
	cancelButton.Visible, bar.Visible = importing, importing
	applyTheme()
end

local function describe(p, pl)
	local lines = {
		string.format("%s · %d × %d samples at %g studs = %g × %g studs", p.name, p.columns, p.rows, p.spacing, p.footprint[1], p.footprint[2]),
		string.format("Origin %.1f, %.1f, %.1f · elevation %.1f … %.1f studs", p.origin[1], p.origin[2], p.origin[3], p.elevation[1], p.elevation[2]),
		string.format("%d × %d voxel columns, %d chunks. Existing terrain inside the footprint from Y %d to %d is replaced.", pl.columns, pl.rows, pl.chunks, pl.floorY, pl.topY),
	}
	if not pl.aligned then
		table.insert(lines, "Warning: not on the 4-stud voxel grid: snapped and resampled, so edges can shift by less than one voxel.")
	end
	if #p.markers > 0 then
		table.insert(lines, string.format("%d marker(s) go to Workspace/AstraeusMarkers (existing ones with the same id are moved).", #p.markers))
	end
	if p.materials then
		table.insert(lines, string.format("Custom materials: %d terrain material colour(s) and %d MaterialVariant(s) in MaterialService (overrides apply to the whole place).", #p.materials.colors, #p.materials.variants))
	end
	if p.ignored > 0 then
		table.insert(lines, string.format("%d scene component(s) in this file (water, roads, objects, plants) are not imported by Astraeus Link.", p.ignored))
	end
	return table.concat(lines, "\n")
end

local Selection = game:GetService("Selection")

local function buildScatterRows(list)
	for _, ch in scatterList:GetChildren() do
		if ch:IsA("Frame") then ch:Destroy() end
	end
	local counts, order = {}, {}
	for _, it in list do
		local sc = it.pkg.scatter
		if sc then
			for k = 0, sc.count - 1 do
				local _, _, _, _, _, cat = LinkPackage.scatterPoint(it.pkg, k)
				local name = sc.categories[cat]
				if name then
					if not counts[name] then table.insert(order, name) end
					counts[name] = (counts[name] or 0) + 1
				end
			end
		end
	end
	scatterList.Visible = #order > 0
	scatterList.Size = UDim2.new(1, 0, 0, math.min(#order, 6) * 30)
	for i, name in order do
		local row = Instance.new("Frame")
		row.Size = UDim2.new(1, -8, 0, 26)
		row.BackgroundTransparency = 1
		row.LayoutOrder = i
		local l = Instance.new("TextLabel")
		l.Size = UDim2.new(1, -110, 1, 0)
		l.BackgroundTransparency = 1
		l.TextXAlignment = Enum.TextXAlignment.Left
		l.TextTruncate = Enum.TextTruncate.AtEnd
		l.Font = Enum.Font.SourceSans
		l.TextSize = 14
		l.TextColor3 = color(Enum.StudioStyleGuideColor.MainText)
		local function show()
			local t = templates[name]
			l.Text = string.format("%s · %d · %s", name, counts[name], if t then t.Name else "not placed")
		end
		show()
		l.Parent = row
		local b = Instance.new("TextButton")
		b.Size = UDim2.new(0, 104, 1, 0)
		b.Position = UDim2.new(1, -104, 0, 0)
		b.Text = "Use selection"
		b.Font = Enum.Font.SourceSans
		b.TextSize = 14
		b.BackgroundColor3 = color(Enum.StudioStyleGuideColor.Button)
		b.TextColor3 = color(Enum.StudioStyleGuideColor.ButtonText)
		b.Parent = row
		b.Activated:Connect(function()
			local s = Selection:Get()[1]
			if s and (s:IsA("Model") or s:IsA("BasePart")) then
				templates[name] = s
				status.Text = string.format("%s will be placed as %s.", name, s.Name)
			else
				templates[name] = nil
				status.Text = "Select one Model or Part in the Explorer first (selecting nothing clears the category)."
			end
			show()
		end)
		row.Parent = scatterList
	end
end

-- Several files are the tiles of one tiled export (<name>_x00_z00.astlink ...): imported in name order.
local function describeMany(list)
	local columns, chunks = 0, 0
	for _, it in list do
		columns += it.plan.columns * it.plan.rows
		chunks += it.plan.chunks
	end
	local unaligned = false
	for _, it in list do unaligned = unaligned or not it.plan.aligned end
	return string.format("%d tiles of %s · %d voxel columns, %d chunks. Existing terrain inside each tile is replaced.%s",
		#list, list[1].pkg.name, columns, chunks, if unaligned then "\nWarning: some tiles are not on the 4-stud voxel grid." else "")
end

chooseButton.Activated:Connect(function()
	if busy then return end
	local ok, files = pcall(function() return StudioService:PromptImportFilesAsync({ "astlink", "wfgworld" }) end)
	if not ok then
		status.Text = "Could not open the file dialog: " .. tostring(files)
		return
	end
	if not files or #files == 0 then return end -- dialog closed
	table.sort(files, function(a, b) return a.Name < b.Name end)
	busy = true
	refresh()
	local list, err = {}, nil
	for _, file in files do
		status.Text = "Reading " .. file.Name .. "…"
		local readOk, contents = pcall(function() return file:GetBinaryContents() end)
		local p, e
		if readOk then p, e = LinkPackage.parse(contents) else e = "could not be read: " .. tostring(contents) end
		contents = nil
		if not p then
			err = file.Name .. ": " .. tostring(e)
			break
		end
		if #list > 0 and p.projectId ~= list[1].pkg.projectId then
			err = file.Name .. " belongs to a different project; choose the tiles of one export only."
			break
		end
		table.insert(list, { pkg = p, plan = Voxels.plan(p) })
	end
	busy = false
	if err then
		items = nil
		info.Text = ""
		status.Text = err
	else
		items = list
		info.Text = if #list == 1 then describe(list[1].pkg, list[1].plan) else describeMany(list)
		buildScatterRows(list)
		status.Text = if scatterList.Visible then "Ready. For plants and props, select a model and press Use selection per category (optional)." else "Ready. Ctrl+Z undoes the whole import."
	end
	refresh()
end)

importButton.Activated:Connect(function()
	if busy or not items then return end
	busy, importing, stop = true, true, false
	fill.Size = UDim2.fromScale(0, 1)
	refresh()
	local t0 = os.clock()
	local ok, err = Importer.run(items, function(f, text)
		fill.Size = UDim2.fromScale(f, 1)
		status.Text = text
	end, function() return stop end, templates)
	busy, importing = false, false
	if ok then
		status.Text = string.format("Imported %s in %.1f s. Ctrl+Z undoes it.", items[1].pkg.name, os.clock() - t0)
	elseif err == "cancelled" then
		status.Text = "Cancelled. The terrain was left as it was."
	else
		status.Text = "Import failed, nothing was changed: " .. err
	end
	refresh()
end)

cancelButton.Activated:Connect(function()
	stop = true
	status.Text = "Cancelling…"
end)

button.Click:Connect(function()
	widget.Enabled = not widget.Enabled
end)
widget:GetPropertyChangedSignal("Enabled"):Connect(function()
	button:SetActive(widget.Enabled)
end)
plugin.Unloading:Connect(function()
	stop = true
end)

refresh()
