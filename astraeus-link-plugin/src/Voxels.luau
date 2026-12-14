--!nonstrict
-- Pure voxel math (no writes), following docs/wfgworld-schema.md section 2 and WorldForger AstraeusTerrain:
-- * the import region is snapped to Roblox's global 4-stud grid; voxel column (c, r) covers
--   [x0 + 4c, x0 + 4c + 4) x [z0 + 4r, z0 + 4r + 4) and samples the heightfield bilinearly (section 2.1) at its centre;
-- * materials are the nearest sample;
-- * solid occupancy is measured from the voxel centre with the neighbour-aware least-squares fit
--   (AstraeusWater.solidOccupancy);
-- * no one-voxel shift: that is a property of Studio's heightmap importer (section 2.2), not of WriteVoxels.
local LinkPackage = require(script.Parent.LinkPackage)

local V = {}
V.VOXEL = 4
V.MAX_CHUNK_CELLS = 262144 -- voxels per WriteVoxels call
V.MAX_CHUNK_COLUMNS = 32

local AIR = Enum.Material.Air

local function align(v: number): number
	return math.floor(v / 4) * 4
end

-- Section 2.1, exact operation order. Height relative to origin[2] at package-frame world (x, z).
function V.sampleBilinear(pkg: LinkPackage.Package, x: number, z: number): number
	local sp, cols, rows = pkg.spacing, pkg.columns, pkg.rows
	local u = math.clamp((x - pkg.origin[1]) / sp - 0.5, 0, cols - 1)
	local v = math.clamp((z - pkg.origin[3]) / sp - 0.5, 0, rows - 1)
	local i0, j0 = math.min(math.floor(u), cols - 2), math.min(math.floor(v), rows - 2)
	local fx, fz = u - i0, v - j0
	local h00, h10 = LinkPackage.height(pkg, i0, j0), LinkPackage.height(pkg, i0 + 1, j0)
	local h01, h11 = LinkPackage.height(pkg, i0, j0 + 1), LinkPackage.height(pkg, i0 + 1, j0 + 1)
	local a = h00 + (h10 - h00) * fx
	local b = h01 + (h11 - h01) * fx
	return a + (b - a) * fz
end

-- Nearest-sample lookup (section 2.1).
function V.materialAt(pkg: LinkPackage.Package, x: number, z: number): Enum.Material
	local i = math.clamp(math.floor((x - pkg.origin[1]) / pkg.spacing), 0, pkg.columns - 1)
	local j = math.clamp(math.floor((z - pkg.origin[3]) / pkg.spacing), 0, pkg.rows - 1)
	return LinkPackage.material(pkg, i, j)
end

-- Solid occupancy of the voxel with bottom vy under surface S; e, w, n, s are the neighbour columns' surfaces.
-- Roblox's mesher puts the surface toward an empty neighbour at the voxel centre + 4 * occupancy.
function V.solidOccupancy(S: number, vy: number, e: number, w: number, n: number, s: number): number
	local c = vy + 2
	local D = S - c
	if D <= 0 then return 0 end
	local a, aa = 0, 0
	if D < 4 then a, aa = 1, 1 end
	-- A neighbour whose surface is at or below this voxel's centre is empty here: a horizontal crossing.
	if e <= c then local g = (S - e) / 4; a += g; aa += g * g end
	if w <= c then local g = (S - w) / 4; a += g; aa += g * g end
	if n <= c then local g = (S - n) / 4; a += g; aa += g * g end
	if s <= c then local g = (S - s) / 4; a += g; aa += g * g end
	if aa == 0 then return 1 end
	local o = math.min(D * a / (4 * aa), 1)
	return if o < 0.002 then 0 else o
end

export type Plan = {
	x0: number,
	z0: number,
	columns: number,
	rows: number,
	originY: number,
	deltaX: number,
	deltaZ: number,
	floorY: number,
	topY: number,
	layers: number,
	chunk: number,
	chunksX: number,
	chunksZ: number,
	chunks: number,
	voxels: number,
	aligned: boolean, -- sample-exact (no resampling, no sub-voxel shift)
}

-- The write region for the package placed at `origin` (default: the package origin). Existing terrain inside
-- [x0, x0 + 4 columns) x [floorY, topY) x [z0, z0 + 4 rows) is replaced.
function V.plan(pkg: LinkPackage.Package, origin: { number }?): Plan
	local o = origin or pkg.origin
	local x0, z0 = align(o[1]), align(o[3])
	local columns = math.ceil((o[1] + pkg.footprint[1] - x0) / 4)
	local rows = math.ceil((o[3] + pkg.footprint[2] - z0) / 4)
	local floorY = align(o[2] + pkg.elevation[1] - 8)
	local topY = math.ceil((o[2] + pkg.elevation[2] + 4) / 4) * 4
	local layers = (topY - floorY) // 4
	local cs = math.clamp(math.floor(math.sqrt(V.MAX_CHUNK_CELLS / math.max(layers, 1))), 1, V.MAX_CHUNK_COLUMNS)
	local cx, cz = math.ceil(columns / cs), math.ceil(rows / cs)
	return {
		x0 = x0, z0 = z0, columns = columns, rows = rows,
		originY = o[2], deltaX = o[1] - pkg.origin[1], deltaZ = o[3] - pkg.origin[3],
		floorY = floorY, topY = topY, layers = layers,
		chunk = cs, chunksX = cx, chunksZ = cz, chunks = cx * cz,
		voxels = columns * rows * layers,
		aligned = pkg.spacing == 4 and o[1] % 4 == 0 and o[3] % 4 == 0,
	}
end

-- WriteVoxels input for chunk (cx, cz), zero-based: region, materials[x][y][z], occupancy[x][y][z].
-- Heights are sampled with a one-column apron so edge columns see their real neighbours.
function V.chunk(pkg: LinkPackage.Package, plan: Plan, cx: number, cz: number): (Region3, { any }, { any })
	local c0, r0 = cx * plan.chunk, cz * plan.chunk
	local cw, ch = math.min(plan.chunk, plan.columns - c0), math.min(plan.chunk, plan.rows - r0)
	local gw = cw + 2
	local hs = table.create(gw * (ch + 2), 0)
	for z = 1, ch + 2 do
		local wz = plan.z0 + (r0 + z - 2 + 0.5) * 4 - plan.deltaZ -- package frame
		for x = 1, gw do
			local wx = plan.x0 + (c0 + x - 2 + 0.5) * 4 - plan.deltaX
			hs[(z - 1) * gw + x] = plan.originY + V.sampleBilinear(pkg, wx, wz)
		end
	end
	local layers, floorY = plan.layers, plan.floorY
	local mats, occ = table.create(cw), table.create(cw)
	for x = 1, cw do
		mats[x], occ[x] = table.create(layers), table.create(layers)
		for v = 1, layers do
			mats[x][v], occ[x][v] = table.create(ch, AIR), table.create(ch, 0)
		end
	end
	for z = 1, ch do
		local wz = plan.z0 + (r0 + z - 0.5) * 4 - plan.deltaZ
		for x = 1, cw do
			local k = z * gw + x + 1
			local S = hs[k]
			local e, w, n, s = hs[k + 1], hs[k - 1], hs[k + gw], hs[k - gw]
			local m = V.materialAt(pkg, plan.x0 + (c0 + x - 0.5) * 4 - plan.deltaX, wz)
			local colM, colO = mats[x], occ[x]
			for v = 1, layers do
				local f = V.solidOccupancy(S, floorY + (v - 1) * 4, e, w, n, s)
				if f > 0 then
					colM[v][z], colO[v][z] = m, f
				end
			end
		end
	end
	local min = Vector3.new(plan.x0 + c0 * 4, floorY, plan.z0 + r0 * 4)
	return Region3.new(min, min + Vector3.new(cw * 4, layers * 4, ch * 4)), mats, occ
end

return V
