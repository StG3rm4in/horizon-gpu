// Ore blobs (Horizon's OreFeature::do_place, ore_feature.rs, 26.4): one block of 128 threads per blob.
// Sphere pruning in the CPU's order, one Y interval per column of the blob's box (the lowest and the
// highest cell of any remaining sphere there: the cells between two spheres of a column are in it
// too), then, for each row (x, y) of the box, the mask of the z whose column's interval holds y. The
// order of the cells is not kept: the CPU only uses it for ores without an air exposure test or a
// per-cell draw.
//
// Input IN (a single upload): BH (nb int4), BS (nb int4), BL (nb int4), then SP (doubles). Per blob b:
// BH[b] = {first sphere, number of spheres, first row of MK, sx | sy << 8}; BS[b] = {x_start, y_start,
// z_start, 0}; BL[b] = {the length of a segment (a double, low word first), the level's lowest and
// highest Y}. SP: x, y, z, r of each sphere (before pruning).
// Output OUT (a single readback): ER (nb int) then MK, sx * sy masks per blob (row x * sy + y, bit
// z). ER[b] != 0: a sphere or a cell outside the box, the blob must go through the CPU.

#define MS_MAX 64    // spheres per blob (size <= 64)
#define MS_SIDE 32   // sx <= 26 for size <= 64; a row's mask has 32 bits
#define MS_NONE 2147483647

extern "C" __global__ void kore_blobs(const unsigned *IN, unsigned *OUT, int nb)
{
    const int b = blockIdx.x;
    if (b >= nb)
        return;
    const int4 *BH = (const int4 *)IN;
    const int4 *BS = (const int4 *)(IN + 4 * (long)nb);
    const int4 *BL = (const int4 *)(IN + 8 * (long)nb);
    const double *SP = (const double *)(IN + 12 * (long)nb);
    int *ER = (int *)OUT;
    unsigned *MK = OUT + nb;
    const int4 h = BH[b];
    const int4 s = BS[b];
    const int4 l = BL[b];
    const double segment = __hiloint2double(l.y, l.x);
    const int n = h.y, sx = h.w & 255, sy = (h.w >> 8) & 255;
    const int t = threadIdx.x;
    __shared__ double C[MS_MAX][3];
    __shared__ double R[MS_MAX];
    // Per sphere: its first column (x, z) and how many it spans along each
    __shared__ int BX[MS_MAX][4];
    __shared__ int START[MS_MAX + 1];
    // Per column x * sx + z: its Y interval, LOW = MS_NONE when no sphere has a cell there
    __shared__ int LOW[MS_SIDE * MS_SIDE], HIGH[MS_SIDE * MS_SIDE];
    __shared__ int error;
    if (n > MS_MAX || sx > MS_SIDE) {
        if (t == 0)
            ER[b] = 1;
        return;
    }
    if (t == 0)
        error = 0;
    for (int i = t; i < n; i += blockDim.x) {
        const double *v = SP + 4 * (long)(h.x + i);
        C[i][0] = v[0];
        C[i][1] = v[1];
        C[i][2] = v[2];
        R[i] = v[3];
    }
    for (int i = t; i < sx * sx; i += blockDim.x) {
        LOW[i] = MS_NONE;
        HIGH[i] = -MS_NONE - 1;
    }
    __syncthreads();

    // Pruning (prune_spheres): i1 in order. The distance of two spheres is the gap of their indices
    // times the segment's length, not measured between their centres. For a fixed i1, the (increasing)
    // i2 loop removes each smaller i2 that satisfies dr * dr > d * d up to the first larger i2 that
    // satisfies it, which removes i1: after that, i1 (radius -1) removes nothing more. The radii the
    // i2 loop reads are those from before it. The CPU leaves the loop once d exceeds the largest
    // radius: from there |dr| < d, so no pair it skips satisfies the test.
    if (t < 32) {
        for (int i1 = 0; i1 + 1 < n; i1++) {
            const double r1 = R[i1];
            if (r1 <= 0.0)
                continue;
            for (int j0 = i1 + 1; j0 < n; j0 += 32) {
                const int i2 = j0 + t;
                bool removed = false, mine = false;
                if (i2 < n) {
                    const double r2 = R[i2];
                    if (r2 > 0.0) {
                        const double d = __dmul_rn((double)(i2 - i1), segment);
                        const double dr = __dsub_rn(r1, r2);
                        if (__dmul_rn(dr, dr) > __dmul_rn(d, d)) {
                            if (dr > 0.0)
                                removed = true;
                            else
                                mine = true;
                        }
                    }
                }
                const unsigned bm = __ballot_sync(0xffffffffu, mine);
                const int k = bm ? __ffs(bm) - 1 : 32;
                if (removed && t < k)
                    R[i2] = -1.0;
                __syncwarp();
                if (bm) {
                    if (t == 0)
                        R[i1] = -1.0;
                    __syncwarp();
                    break;
                }
            }
            __syncwarp();
        }
    }
    __syncthreads();

    // The columns of each sphere (sphere_box): low = max(floor(c - r), start), high = floor(c + r)
    // clamped to [low, bound]
    const int xb = s.x + sx - 1, zb = s.z + sx - 1;
    for (int i = t; i < n; i += blockDim.x) {
        const double r = R[i];
        int xl = 0, nx = 0, zl = 0, nz = 0;
        if (!(r < 0.0)) {
            xl = max(__double2int_rd(__dsub_rn(C[i][0], r)), s.x);
            zl = max(__double2int_rd(__dsub_rn(C[i][2], r)), s.z);
            if (xl > xb || zl > zb) {
                error = 1;
            } else {
                nx = min(max(__double2int_rd(__dadd_rn(C[i][0], r)), xl), xb) - xl + 1;
                nz = min(max(__double2int_rd(__dadd_rn(C[i][2], r)), zl), zb) - zl + 1;
            }
        }
        BX[i][0] = xl;
        BX[i][1] = nx;
        BX[i][2] = zl;
        BX[i][3] = nz;
    }
    __syncthreads();
    if (t == 0) {
        int acc = 0;
        for (int i = 0; i < n; i++) {
            START[i] = acc;
            acc += BX[i][1] * BX[i][3];
        }
        START[n] = acc;
    }
    __syncthreads();

    // The interval of a sphere in a column (sphere_column_range), clamped to the level, joined to the
    // column's
    const int total = START[n];
    for (int w = t; w < total; w += blockDim.x) {
        int i = 0;
        while (START[i + 1] <= w)
            i++;
        const int k = w - START[i], nz = BX[i][3];
        const int x = BX[i][0] + k / nz, z = BX[i][2] + k % nz;
        const double r = R[i];
        const double dx = __dsub_rn(__dadd_rn((double)x, 0.5), C[i][0]);
        const double rx = __dsub_rn(__dmul_rn(r, r), __dmul_rn(dx, dx));
        if (rx <= 0.0)
            continue;
        const double dz = __dsub_rn(__dadd_rn((double)z, 0.5), C[i][2]);
        const double rxz = __dsub_rn(rx, __dmul_rn(dz, dz));
        if (rxz <= 0.0)
            continue;
        const double dy = __dsqrt_rn(rxz), cy = __dsub_rn(C[i][1], 0.5);
        const int lo = max(__double2int_rd(__dsub_rn(cy, dy)) + 1, l.z);
        const int hi = min(__double2int_ru(__dadd_rn(cy, dy)) - 1, l.w);
        if (lo > hi)
            continue;
        const int column = (x - s.x) * sx + (z - s.z);
        atomicMin(&LOW[column], lo);
        atomicMax(&HIGH[column], hi);
    }
    __syncthreads();

    for (int i = t; i < sx * sx; i += blockDim.x)
        if (LOW[i] != MS_NONE && (LOW[i] < s.y || HIGH[i] - s.y >= sy))
            error = 1;
    for (int r = t; r < sx * sy; r += blockDim.x) {
        const int x = r / sy, y = s.y + r % sy;
        unsigned bits = 0;
        for (int z = 0; z < sx; z++) {
            const int column = x * sx + z;
            if (LOW[column] <= y && y <= HIGH[column])
                bits |= 1u << z;
        }
        MK[h.z + r] = bits;
    }
    __syncthreads();
    if (t == 0)
        ER[b] = error;
}
