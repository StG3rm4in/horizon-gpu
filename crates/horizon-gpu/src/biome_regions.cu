// Biomes of a region of R x R chunks with mod biome regions (RegionBiomeSource): biomes.cu's three
// steps, with a tree per column. After biomes.cu, random.cu and regions.cu.
//
// 1. kbi_climate (biomes.cu), unchanged.
// 2. kbi_owner, one thread per column: the column's tree (rg_tree), in OWN.
// 3. kbi_search_rg, one thread per quart: kbi_search in the tree of the quart's column, whose root
//    is node TR[t] of the trees' common numbering. BEST: that first leaf at the minimum, in the
//    common numbering; FMIN: the minimum.
// 4. kbi_order_rg, one block per chunk: kbi_order with one `last` per tree. The chunk's CPU
//    resolver (RegionResolver) keeps one climate search per index, each with its own previous
//    leaf, and a quart goes through its column's: the chain applies, quart by quart in fill
//    order, the `last` of the quart's tree, then sets it.
//
// E, L and IDS hold every tree: a branch's first child and a leaf's entry are in the common
// numbering. At most BR_TREES trees (BiomeGpu::with_regions checks it).
#define BR_TREES 64

extern "C" __global__ void kbi_owner(int cx0, int cz0, int r, int legacy, unsigned long long LO, unsigned long long HI,
                                     int cell, const int *__restrict__ ENDS, int nslots,
                                     const unsigned *__restrict__ RT, int *OWN) {
  int col = blockIdx.x * blockDim.x + threadIdx.x;
  int columns = r * r * 16;
  if (col >= columns) return;
  int c = col >> 4, dx = (col >> 2) & 3, dz = col & 3;
  int qx = (int)((unsigned)(cx0 + c % r) * 4u + (unsigned)dx);
  int qz = (int)((unsigned)(cz0 + c / r) * 4u + (unsigned)dz);
  OWN[col] = rg_tree(legacy, LO, HI, cell, ENDS, nslots, RT, qx, qz);
}

// kbi_search's traversal below `root`; a root that is a leaf is the answer.
__device__ __forceinline__ int br_search(unsigned root, const long long *v, const long long *__restrict__ E,
                                         const unsigned *__restrict__ L, int *ERR, long long &fit) {
  int best = -1;
  fit = 0x7fffffffffffffffLL;
  if (L[2 * root + 1] == 0) {
    best = (int)root;
    fit = bi_distance(E, (int)root, v);
  } else {
    unsigned pi[BI_STACK], pf[BI_STACK];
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
      long long low = bi_distance(E, child, v);
      if (fit > low) {
        unsigned n = L[2 * child + 1];
        if (n == 0) {
          fit = low;
          best = child;
        } else if (sp < BI_STACK) {
          pi[sp] = L[2 * child];
          pf[sp] = L[2 * child] + n;
          ++sp;
        } else {
          atomicOr(ERR, BI_E_STACK);
          break;
        }
      }
    }
  }
  return best;
}

extern "C" __global__ void kbi_search_rg(int r, int nqy, const float *__restrict__ QF, long long *Q, int *BEST,
                                         long long *FMIN, const long long *__restrict__ E,
                                         const unsigned *__restrict__ L, const int *__restrict__ OWN,
                                         const unsigned *__restrict__ TR, int *ERR) {
  long i = (long)blockIdx.x * blockDim.x + threadIdx.x;
  int par = 16 * nqy;
  if (i >= (long)r * r * par) return;
  int c = (int)(i / par), k = (int)(i % par);
  int s = k >> 6, rest = k & 63;
  int dx = rest >> 4, dy = (rest >> 2) & 3, dz = rest & 3;
  int col = c * 16 + dx * 4 + dz;
  const float *f = QF + ((long)(s * 4 + dy) * (r * r * 16) + col) * 6;
  long long v[6];
#pragma unroll
  for (int a = 0; a < 6; ++a) {
    v[a] = bi_quantize(f[a]);
    Q[6 * i + a] = v[a];
  }
  long long fit;
  int best = br_search(TR[OWN[col]], v, E, L, ERR, fit);
  if (best < 0) {
    atomicOr(ERR, BI_E_EMPTY);
    best = 0;
  }
  BEST[i] = best;
  FMIN[i] = fit;
}

// kbi_order, with `last` per tree: the tree of quart k is its column's.
extern "C" __global__ void kbi_order_rg(int r, int nqy, int ntrees, const long long *__restrict__ Q,
                                        const int *__restrict__ BEST, const long long *__restrict__ FMIN,
                                        const long long *__restrict__ E, const unsigned *__restrict__ L,
                                        const int *__restrict__ OWN, const unsigned *__restrict__ IDS,
                                        unsigned *OUT, int *ERR) {
  __shared__ long long sq[6 * BI_TILE];
  __shared__ long long sf[BI_TILE];
  __shared__ int sb[BI_TILE];
  __shared__ int st[BI_TILE];
  int c = blockIdx.x, t = threadIdx.x;
  int par = 16 * nqy;
  long base = (long)c * par;
  int last[BR_TREES];
  for (int a = 0; a < ntrees; ++a) last[a] = -1;
  // The row of the node `held`, the previous leaf last compared.
  int held = -1;
  long long e[13];
  for (int k0 = 0; k0 < par; k0 += BI_TILE) {
    int n = min(BI_TILE, par - k0);
    if (t < n) {
      int rest = (k0 + t) & 63;
      sb[t] = BEST[base + k0 + t];
      sf[t] = FMIN[base + k0 + t];
      st[t] = OWN[c * 16 + (rest >> 4) * 4 + (rest & 3)];
    }
    for (int a = t; a < 6 * n; a += blockDim.x) sq[a] = Q[6 * (base + k0) + a];
    __syncthreads();
    if (t == 0) {
      for (int k = 0; k < n; ++k) {
        int res = sb[k];
        int prev = last[st[k]];
        if (prev >= 0 && prev != res) {
          if (prev != held) {
            held = prev;
#pragma unroll
            for (int a = 0; a < 13; ++a) e[a] = E[13 * (size_t)prev + a];
          }
          if (bi_distance_row(e, sq + 6 * k) == sf[k]) res = prev;
        }
        last[st[k]] = res;
        sb[k] = res;
      }
    }
    __syncthreads();
    if (t < n) {
      unsigned id = IDS[L[2 * sb[t]]];
      if (id == 0xffffffffu) atomicOr(ERR, BI_E_ID);
      OUT[base + k0 + t] = id;
    }
    __syncthreads();
  }
}
