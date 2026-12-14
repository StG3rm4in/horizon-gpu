// Biome searches with mod biome regions (LocateGpu::with_regions): locate.cu's search in the tree
// of each quart's column. After locate.cu, random.cu and regions.cu.
//
// 1. kbl_climate (locate.cu), unchanged.
// 2. kbl_owner, one thread per column: the column's tree (rg_tree), in OWN.
// 3. kbl_search_rg, one thread per quart: kbl_search below the root of the quart's tree (node TR[t]
//    of the trees' common numbering). BEST: the first leaf at the smallest distance, in its own
//    tree's numbering (ClimateIndex::tree of that index), and TREE: the tree, so that the CPU
//    replays the quart with that index's climate search, as RegionResolver sends it there.
//    Quart i's column is i / nqy, or i itself with `own`.

extern "C" __global__ void kbl_owner(const int *__restrict__ XZ, int ncol, int legacy, unsigned long long LO,
                                     unsigned long long HI, int cell, const int *__restrict__ ENDS, int nslots,
                                     const unsigned *__restrict__ RT, int *OWN) {
  int col = blockIdx.x * blockDim.x + threadIdx.x;
  if (col >= ncol) return;
  OWN[col] = rg_tree(legacy, LO, HI, cell, ENDS, nslots, RT, XZ[2 * col], XZ[2 * col + 1]);
}

extern "C" __global__ void kbl_search_rg(int n, int nqy, int own, const float *__restrict__ QF, int *BEST, int *TREE,
                                         const long long *__restrict__ E, const unsigned *__restrict__ L,
                                         const int *__restrict__ OWN, const unsigned *__restrict__ TR, int *ERR) {
  long i = (long)blockIdx.x * blockDim.x + threadIdx.x;
  if (i >= n) return;
  long long v[6];
#pragma unroll
  for (int a = 0; a < 6; ++a) v[a] = bl_quantize(QF[6 * i + a]);
  int tree = OWN[own ? i : i / nqy];
  unsigned root = TR[tree];
  int best = -1;
  long long fit = 0x7fffffffffffffffLL;
  if (L[2 * root + 1] == 0) {
    best = (int)root;
  } else {
    unsigned pi[BL_STACK], pf[BL_STACK];
    int sp = 1;
    pi[0] = L[2 * root];
    pf[0] = L[2 * root] + L[2 * root + 1];
    while (sp > 0) {
      int t = sp - 1;
      if (pi[t] >= pf[t]) {
        --sp;
        continue;
      }
      int child = (int)pi[t]++;
      long long low = bl_distance(E, child, v);
      if (fit > low) {
        unsigned c = L[2 * child + 1];
        if (c == 0) {
          fit = low;
          best = child;
        } else if (sp < BL_STACK) {
          pi[sp] = L[2 * child];
          pf[sp] = L[2 * child] + c;
          ++sp;
        } else {
          atomicOr(ERR, BL_E_STACK);
          break;
        }
      }
    }
  }
  if (best < 0) {
    atomicOr(ERR, BL_E_EMPTY);
    best = (int)root;
  }
  BEST[i] = best - (int)root;
  TREE[i] = tree;
}
