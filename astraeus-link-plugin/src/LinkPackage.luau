--!nonstrict
-- Reads the terrain of a Link package (.astlink) or a full .wfgworld package: the container of
-- docs/wfgworld-schema.md section 1 (magic, header, CRC-32 manifest, CRC-32 payloads) and only the
-- `terrain.height` (f32 LE) and `terrain.materials` (u8 index into extra.palette) payloads.
-- Components (water, splines, objects, plants) are counted and ignored; their effect on heights and paint is baked.
local Http = game:GetService("HttpService")

local P = {}
P.MAX_FILE_BYTES = 256 * 1048576
P.MAX_MANIFEST_BYTES = 16 * 1048576
P.MAX_DIM = 4096
P.MAX_COORD = 1000000
P.MAX_JSON_DEPTH = 128
P.SCHEMA_MAJOR = 1
P.MAX_MARKERS = 4096
P.MAX_SCATTER = 500000
P.MAX_CATEGORIES = 2048
P.MAX_SLOTS = 32
P.MATERIAL_TYPE = "roblox.material_variants"
P.MAP_PROPERTIES = { "ColorMap", "NormalMap", "RoughnessMap" }
-- marker.point kinds and their part colours (same as the editor's MarkerKind::color).
P.MARKER_COLORS = {
	spawn = Color3.fromRGB(60, 200, 90),
	town = Color3.fromRGB(230, 170, 50),
	checkpoint = Color3.fromRGB(70, 150, 240),
	landmark = Color3.fromRGB(200, 80, 200),
	bridge = Color3.fromRGB(160, 120, 80),
	tunnel = Color3.fromRGB(110, 110, 120),
}
-- marker.span kinds (bridge and tunnel markers along a road or path).
P.SPAN_KINDS = { bridge = true, tunnel = true }

local CRC_TABLE = table.create(256, 0)
for i = 0, 255 do
	local c = i
	for _ = 1, 8 do
		c = if bit32.band(c, 1) == 1 then bit32.bxor(0xEDB88320, bit32.rshift(c, 1)) else bit32.rshift(c, 1)
	end
	CRC_TABLE[i + 1] = c
end

-- IEEE CRC-32. Yields every 4 MiB when the caller can yield, so a large file does not freeze Studio.
function P.crc32(b: buffer, offset: number, length: number): number
	local crc, readu8 = 0xFFFFFFFF, buffer.readu8
	local yieldable = coroutine.isyieldable()
	for i = offset, offset + length - 1 do
		crc = bit32.bxor(CRC_TABLE[bit32.band(bit32.bxor(crc, readu8(b, i)), 0xFF) + 1], bit32.rshift(crc, 8))
		if yieldable and (i - offset) % 4194304 == 4194303 then task.wait() end
	end
	return bit32.bxor(crc, 0xFFFFFFFF)
end

local function isInt(v: any): boolean
	return type(v) == "number" and v == v and v % 1 == 0
end

local function isCoord(v: any): boolean
	return type(v) == "number" and v == v and v >= -P.MAX_COORD and v <= P.MAX_COORD
end

-- Nesting depth of JSON text, checked before JSONDecode (Studio's decoder crashes on very deep input).
local function tooDeep(text: string, limit: number): boolean
	local depth, inString, escaped = 0, false, false
	for i = 1, #text do
		local c = string.byte(text, i)
		if inString then
			if escaped then escaped = false elseif c == 92 then escaped = true elseif c == 34 then inString = false end
		elseif c == 34 then
			inString = true
		elseif c == 123 or c == 91 then
			depth += 1
			if depth > limit then return true end
		elseif c == 125 or c == 93 then
			depth -= 1
		end
	end
	return false
end

export type Package = {
	name: string,
	projectId: string,
	columns: number,
	rows: number,
	spacing: number,
	origin: { number }, -- world x, y, z of the min-X/min-Z footprint corner
	footprint: { number },
	elevation: { number }, -- lo, hi relative to origin[2]
	buffer: buffer,
	heightOffset: number, -- byte offset of terrain.height in buffer
	materialOffset: number,
	palette: { Enum.Material }, -- index 0 at palette[1]
	-- position (a span's start) and span.finish: y relative to origin[2]
	markers: { { uuid: string, kind: string, name: string, position: { number }, span: { finish: { number }, width: number, height: number, spline: string? }? } },
	scatter: { categories: { string }, offset: number, count: number }?, -- scatter.points records in buffer
	-- roblox.material_variants (F68): terrain material colours, and MaterialVariants for slots with textures
	materials: { colors: { { material: Enum.Material, color: Color3 } }, variants: { { name: string, base: Enum.Material, maps: { [string]: string } } } }?,
	ignored: number, -- components left out
	generator: string,
}

local function fail(message: string): (Package?, string?)
	return nil, message
end

-- Parses File:GetBinaryContents(). Returns (package, nil) or (nil, message). Never writes anything.
function P.parse(contents: string): (Package?, string?)
	if type(contents) ~= "string" then return fail("The file could not be read.") end
	local size = #contents
	if size > P.MAX_FILE_BYTES then
		return fail(string.format("The file is %d MB; the plugin reads up to %d MB.", size // 1048576, P.MAX_FILE_BYTES // 1048576))
	end
	if size < 32 or string.sub(contents, 1, 8) ~= "WFGWORLD" then
		return fail("Not a Link package (the file does not start with the WFGWORLD header).")
	end
	local b = buffer.fromstring(contents)
	if buffer.readu32(b, 8) ~= 1 then return fail("Unsupported container version " .. buffer.readu32(b, 8) .. ".") end
	if buffer.readu32(b, 12) ~= 32 then return fail("Unexpected header size.") end
	local mlen, mhigh = buffer.readu32(b, 16), buffer.readu32(b, 20)
	if mhigh ~= 0 or mlen > P.MAX_MANIFEST_BYTES then return fail("The manifest is larger than 16 MB.") end
	if 32 + mlen > size then return fail("The file is truncated.") end
	if P.crc32(b, 32, mlen) ~= buffer.readu32(b, 24) then return fail("The file is damaged (manifest checksum mismatch).") end
	local text = buffer.readstring(b, 32, mlen)
	if tooDeep(text, P.MAX_JSON_DEPTH) then return fail("The manifest is nested too deeply.") end
	local ok, m = pcall(Http.JSONDecode, Http, text)
	if not ok or type(m) ~= "table" then return fail("The manifest is not valid JSON.") end
	if m.format ~= "worldforger-world-package" or type(m.schema) ~= "table" or m.schema[1] ~= P.SCHEMA_MAJOR then
		return fail("Unsupported package format or schema.")
	end
	local w = m.world
	if type(w) ~= "table" or type(w.samples) ~= "table" or type(w.origin) ~= "table" or type(w.footprint) ~= "table" or type(w.elevation_range) ~= "table" then
		return fail("The world description is missing.")
	end
	local cols, rows = w.samples[1], w.samples[2]
	if not isInt(cols) or not isInt(rows) or cols < 2 or rows < 2 or cols > P.MAX_DIM or rows > P.MAX_DIM then
		return fail("Terrain dimensions are invalid or above 4096 x 4096 samples.")
	end
	local sp = w.sample_spacing
	if type(sp) ~= "number" or not (sp > 0) or sp > 64 then return fail("Invalid sample spacing.") end
	for k = 1, 3 do
		if not isCoord(w.origin[k]) then return fail("The world origin is invalid.") end
	end
	for k = 1, 2 do
		if not isCoord(w.footprint[k]) or w.footprint[k] <= 0 or not isCoord(w.elevation_range[k]) then
			return fail("The footprint or elevation range is invalid.")
		end
	end
	-- Payload table: bounds, overlap, exact end of file, sizes; checksums of the two payloads we use.
	if type(m.payloads) ~= "table" or #m.payloads > 256 then return fail("The payload table is missing or too long.") end
	local base, area, cells = 32 + mlen, size - 32 - mlen, cols * rows
	local byId, ranges = {}, {}
	for _, p in m.payloads do
		if type(p) ~= "table" or type(p.id) ~= "string" or not isInt(p.offset) or not isInt(p.length) or p.offset < 0 or p.length < 0 or not isInt(p.crc32) then
			return fail("Invalid payload entry.")
		end
		if byId[p.id] then return fail("Duplicate payload " .. p.id .. ".") end
		if p.offset + p.length > area then return fail("Payload " .. p.id .. " extends past the end of the file.") end
		byId[p.id] = p
		table.insert(ranges, { p.offset, p.offset + p.length, p.id })
	end
	table.sort(ranges, function(x, y) return x[1] < y[1] end)
	for i = 2, #ranges do
		if ranges[i][1] < ranges[i - 1][2] then return fail("Payloads " .. ranges[i - 1][3] .. " and " .. ranges[i][3] .. " overlap.") end
	end
	if (if #ranges > 0 then ranges[#ranges][2] else 0) ~= area then return fail("Unexpected trailing or missing payload data.") end
	local h, mt = byId["terrain.height"], byId["terrain.materials"]
	if not h or not mt then return fail("The terrain payloads are missing.") end
	for _, e in { { h, 4, "terrain.heightfield" }, { mt, 1, "terrain.materials" } } do
		local p = e[1]
		if p.kind ~= e[3] or type(p.dims) ~= "table" or p.dims[1] ~= cols or p.dims[2] ~= rows or p.length ~= cells * e[2] then
			return fail("Payload " .. p.id .. " does not match the terrain dimensions.")
		end
		if P.crc32(b, base + p.offset, p.length) ~= p.crc32 then return fail("The file is damaged (" .. p.id .. " checksum mismatch).") end
	end
	local hOff, readf32 = base + h.offset, buffer.readf32
	for k = 0, cells - 1 do
		local v = readf32(b, hOff + k * 4)
		if v ~= v or v > P.MAX_COORD or v < -P.MAX_COORD then
			return fail(string.format("Height sample (%d, %d) is not a finite number.", k % cols, k // cols))
		end
	end
	local names = type(mt.extra) == "table" and mt.extra.palette
	if type(names) ~= "table" or #names == 0 or #names > 256 then return fail("The material palette is missing.") end
	local palette = table.create(#names)
	for i, n in names do
		local okm, mat = pcall(function() return (Enum.Material :: any)[n] end)
		palette[i] = if okm and typeof(mat) == "EnumItem" then mat else Enum.Material.Grass -- unknown names fall back to Grass
	end
	-- Scatter placements (F6): 24-byte records x, y, z, yaw_deg, scale (f32) + category (u32). Data only.
	local scatter = nil
	local sc = byId["scatter.points"]
	if sc then
		local cats = type(sc.extra) == "table" and sc.extra.categories
		local count = type(sc.dims) == "table" and sc.dims[1]
		if sc.kind ~= "scatter.points" or not isInt(count) or sc.dims[2] ~= 1 or count > P.MAX_SCATTER or sc.length ~= count * 24
			or type(cats) ~= "table" or #cats == 0 or #cats > P.MAX_CATEGORIES then
			return fail("The scatter payload is malformed.")
		end
		for _, c in cats do
			if type(c) ~= "string" or #c > 200 then return fail("A scatter category name is invalid.") end
		end
		if P.crc32(b, base + sc.offset, sc.length) ~= sc.crc32 then return fail("The file is damaged (scatter.points checksum mismatch).") end
		scatter = { categories = cats, offset = base + sc.offset, count = count }
	end
	local mOff = base + mt.offset
	for k = 0, cells - 1 do
		if buffer.readu8(b, mOff + k) >= #palette then
			return fail(string.format("Material id at (%d, %d) is outside the palette.", k % cols, k // cols))
		end
	end
	-- Markers (marker.point v1): data only. Malformed entries are skipped and counted as ignored.
	local markers, components = {}, if type(m.components) == "table" then m.components else {}
	local function vec(v)
		return type(v) == "table" and isCoord(v[1]) and isCoord(v[2]) and isCoord(v[3])
	end
	local function size(v)
		return type(v) == "number" and v > 0 and v <= 2048
	end
	for _, c in components do
		local isSpan = type(c) == "table" and c.type == "marker.span"
		local p = type(c) == "table" and (c.type == "marker.point" or isSpan) and c.version == 1 and c.params
		if type(p) == "table" and #markers < P.MAX_MARKERS then
			local kindOk = P.MARKER_COLORS[p.kind] ~= nil and (P.SPAN_KINDS[p.kind] == true) == isSpan
			if type(p.uuid) == "string" and #p.uuid >= 1 and #p.uuid <= 64 and c.id == "marker:" .. p.uuid and kindOk
				and type(c.name) == "string" and vec(p.position) and (not isSpan or (vec(p["end"]) and size(p.width) and size(p.height))) then
				local name = string.sub(string.gsub(c.name, "%c", " "), 1, 80)
				local pos = p.position
				local mk = { uuid = p.uuid, kind = p.kind, name = name, position = { pos[1], pos[2], pos[3] } }
				if isSpan then
					local e = p["end"]
					mk.span = { finish = { e[1], e[2], e[3] }, width = p.width, height = p.height, spline = if type(p.spline) == "string" then string.sub(p.spline, 1, 64) else nil }
				end
				table.insert(markers, mk)
			end
		end
	end
	-- Custom materials (roblox.material_variants v1, F68): data only. The first valid component is used; bad
	-- entries are skipped. Asset ids must be plain rbxassetid://<digits> strings (the user's own uploads).
	local materials = nil
	local function enumMaterial(name)
		if type(name) ~= "string" or #name > 40 then return nil end
		local okm, mat = pcall(function() return (Enum.Material :: any)[name] end)
		return if okm and typeof(mat) == "EnumItem" then mat else nil
	end
	local function color3(v)
		if type(v) ~= "table" or type(v[1]) ~= "number" or type(v[2]) ~= "number" or type(v[3]) ~= "number" then return nil end
		local function c(x) return if x == x then math.clamp(x, 0, 1) else 0 end
		return Color3.new(c(v[1]), c(v[2]), c(v[3]))
	end
	local function assetId(v)
		return if type(v) == "string" and #v <= 40 and string.match(v, "^rbxassetid://%d+$") then v else nil
	end
	for _, c in components do
		local p = type(c) == "table" and c.type == P.MATERIAL_TYPE and c.version == 1 and c.params
		if type(p) == "table" and not materials then
			materials = { colors = {}, variants = {} }
			if type(p.colors) == "table" then
				for name, col in p.colors do
					local mat, c3 = enumMaterial(name), color3(col)
					if mat and c3 and #materials.colors < 64 then table.insert(materials.colors, { material = mat, color = c3 }) end
				end
			end
			if type(p.slots) == "table" then
				for _, s in p.slots do
					if #materials.variants >= P.MAX_SLOTS then break end
					local base = type(s) == "table" and enumMaterial(s.base)
					if base and type(s.name) == "string" then
						local maps = { ColorMap = assetId(s.color_map), NormalMap = assetId(s.normal_map), RoughnessMap = assetId(s.roughness_map) }
						local name = string.sub((string.gsub(s.name, "[%c/\\]", " ")), 1, 80)
						if #name > 0 and (maps.ColorMap or maps.NormalMap or maps.RoughnessMap) then
							table.insert(materials.variants, { name = name, base = base, maps = maps })
						end
					end
				end
			end
		end
	end
	local project = if type(m.project) == "table" then m.project else {}
	local gen = if type(m.generator) == "table" then m.generator else {}
	return {
		name = tostring(project.name or "Astraeus terrain"),
		projectId = tostring(project.id or ""),
		columns = cols,
		rows = rows,
		spacing = sp,
		origin = { w.origin[1], w.origin[2], w.origin[3] },
		footprint = { w.footprint[1], w.footprint[2] },
		elevation = { w.elevation_range[1], w.elevation_range[2] },
		buffer = b,
		heightOffset = hOff,
		materialOffset = mOff,
		palette = palette,
		markers = markers,
		scatter = scatter,
		materials = materials,
		ignored = #components - #markers - (if materials then 1 else 0),
		generator = string.format("%s %s", tostring(gen.name or "?"), tostring(gen.version or "")),
	}, nil
end

function P.height(pkg: Package, i: number, j: number): number
	return buffer.readf32(pkg.buffer, pkg.heightOffset + (j * pkg.columns + i) * 4)
end

-- Scatter record k (0-based): x, y (relative to origin[2]), z, yaw_deg, scale, category (1-based for Luau tables).
function P.scatterPoint(pkg: Package, k: number): (number, number, number, number, number, number)
	local b, o = pkg.buffer, pkg.scatter.offset + k * 24
	return buffer.readf32(b, o), buffer.readf32(b, o + 4), buffer.readf32(b, o + 8), buffer.readf32(b, o + 12), buffer.readf32(b, o + 16), buffer.readu32(b, o + 20) + 1
end

function P.material(pkg: Package, i: number, j: number): Enum.Material
	return pkg.palette[buffer.readu8(pkg.buffer, pkg.materialOffset + j * pkg.columns + i) + 1]
end

return P
