// Mod biome regions (RegionSelector, region_selector.rs, selector version 1): which tree a column
// of quarts searches. Appended, after random.cu, to the biome module (biome_regions.cu) or the
// biome search module (locate_regions.cu) of a world whose multi-noise source has regions only: a
// world without keeps the modules it had.
//
// Cells of `cell` quarts. Cell (cx, cz) draws from at(cx, 0, cz) of the stream
// from_hash_of(salt).fork_positional() of the generator's root, a Xoroshiro factory (LO, HI) or,
// with `legacy`, a legacy one (seed LO): its jitter x and z (next_int(cell)), then its pick
// (next_int(total)), in that order. A column's owner is the nearest jitter point among the 3 x 3
// cells around its own, in squared quarts, the first one in (dz, dx) order on a tie. The pick's
// slot is the first whose end (ENDS, cumulative weights, vanilla's first) is above it; RT maps
// each slot to its tree: vanilla's 0, a substituted region's 0 as well.
//
// Integer arithmetic only. The cell's coordinates are 64-bit for the jitter point and wrap to 32
// bits for at(), as the CPU's `seed`; the distances stay inside 64 bits (cells of at most 2^30).

// LegacyRandomSource.nextInt(bound) (BitRandomSource): a power of two from the top bits, otherwise
// the rejection loop with Java's signed overflow.
__device__ __forceinline__ int rg_lg_next_int_bound(long long &s, int bound) {
  if ((bound & (bound - 1)) == 0) return (int)(((long long)bound * (long long)lg_next(s, 31)) >> 31);
  while (true) {
    int bits = lg_next(s, 31);
    int value = bits % bound;
    if ((int)((unsigned)bits - (unsigned)value + (unsigned)(bound - 1)) >= 0) return value;
  }
}
// RegionSelector::seed: the cell's jitter point in quarts and its pick
__device__ __forceinline__ void rg_cell(int legacy, unsigned long long LO, unsigned long long HI, int cell, int total,
                                        long long cx, long long cz, long long &px, long long &pz, int &pick) {
  int x = (int)(unsigned)(unsigned long long)cx, z = (int)(unsigned)(unsigned long long)cz;
  int jx, jz;
  if (legacy) {
    long long s = lg_at((long long)LO, x, 0, z);
    jx = rg_lg_next_int_bound(s, cell);
    jz = rg_lg_next_int_bound(s, cell);
    pick = rg_lg_next_int_bound(s, total);
  } else {
    unsigned long long lo, hi;
    aq_at(LO, HI, x, 0, z, lo, hi);
    jx = aq_next_int_bound(lo, hi, cell);
    jz = aq_next_int_bound(lo, hi, cell);
    pick = aq_next_int_bound(lo, hi, total);
  }
  px = cx * (long long)cell + jx;
  pz = cz * (long long)cell + jz;
}
// i64::div_euclid by a positive divisor
__device__ __forceinline__ long long rg_floor_div(long long a, long long b) {
  long long q = a / b;
  return (a % b < 0) ? q - 1 : q;
}
// RegionSelector::owner, then the slot's tree
__device__ int rg_tree(int legacy, unsigned long long LO, unsigned long long HI, int cell, const int *__restrict__ ENDS,
                       int nslots, const unsigned *__restrict__ RT, int qx, int qz) {
  long long X = qx, Z = qz, C = cell;
  long long cx = rg_floor_div(X, C), cz = rg_floor_div(Z, C);
  int total = ENDS[nslots - 1];
  long long best = 0x7fffffffffffffffLL;
  int slot = 0;
  for (int dz = -1; dz <= 1; ++dz) {
    for (int dx = -1; dx <= 1; ++dx) {
      long long px, pz;
      int pick;
      rg_cell(legacy, LO, HI, cell, total, cx + dx, cz + dz, px, pz, pick);
      long long ex = px - X, ez = pz - Z;
      long long d = ex * ex + ez * ez;
      if (d < best) {
        best = d;
        int s = 0;
        while (s < nslots && ENDS[s] <= pick) ++s;
        slot = s;
      }
    }
  }
  return (int)RT[slot];
}
