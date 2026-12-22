/* A computed index, i * n + j, checked as Code checks it (whole and in
 * range), two ways. run_double: in doubles, as compiled today. run_exact:
 * each leaf made an integer (checked whole), the sum and product in i64
 * with an overflow check against 2^53, below which double arithmetic on
 * whole numbers is exact, so the answer is the same. Through Code's LLVM:
 *
 *   clang -O2 -Xclang -disable-llvm-passes -ffp-contract=off -march=native \
 *         -S -emit-llvm exact_index_model.c -o m.ll
 *   opt-17 -passes='default<O2>' m.ll -o m.bc && clang -O2 m.bc -o m && ./m
 *
 * 2026-12-14: double 7.2 ms, exact 4.4 ms. docs/todo/list-loops.md. */
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
typedef struct { int tag, heap; double n; } Slot;
__attribute__((noinline)) void slow(void){ fprintf(stderr,"slow\n"); exit(1); }
#define LIM 9007199254740992LL  /* 2^53: below it double arithmetic on whole numbers is exact */
/* a whole double as an integer, or bail */
static inline long long leaf(double d){ long long v = (long long)d; if ((double)v != d || v > LIM || v < -LIM) slow(); return v; }
static inline long long mul(long long a, long long b){ long long r; if (__builtin_mul_overflow(a,b,&r) || r > LIM || r < -LIM) slow(); return r; }
static inline long long add(long long a, long long b){ long long r = a + b; if (r > LIM || r < -LIM) slow(); return r; }
#define N 128
__attribute__((noinline)) double run_double(Slot *a, Slot *b, Slot *c, long long len){
  for(double i=0;i!=N;i+=1)for(double k=0;k!=N;k+=1){ double d=i*N+k; long long ai=(long long)d; if((double)ai!=d||(unsigned long long)ai>=len||a[ai].tag)slow(); double x=a[ai].n;
    for(double j=0;j!=N;j+=1){ double dc=i*N+j, db=k*N+j; long long ci=(long long)dc, bi=(long long)db;
      if((double)ci!=dc||(unsigned long long)ci>=len||(double)bi!=db||(unsigned long long)bi>=len||c[ci].tag||b[bi].tag)slow(); c[ci].n=c[ci].n+x*b[bi].n; } }
  return c[5].n; }
__attribute__((noinline)) double run_exact(Slot *a, Slot *b, Slot *c, long long len){
  double n = N;
  for(double i=0;i!=N;i+=1)for(double k=0;k!=N;k+=1){ long long ai=add(mul(leaf(i),leaf(n)),leaf(k)); if((unsigned long long)ai>=len||a[ai].tag)slow(); double x=a[ai].n;
    for(double j=0;j!=N;j+=1){ long long ci=add(mul(leaf(i),leaf(n)),leaf(j)), bi=add(mul(leaf(k),leaf(n)),leaf(j));
      if((unsigned long long)ci>=len||(unsigned long long)bi>=len||c[ci].tag||b[bi].tag)slow(); c[ci].n=c[ci].n+x*b[bi].n; } }
  return c[5].n; }
static double now(void){ struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t); return t.tv_sec*1e3+t.tv_nsec/1e6; }
int main(void){ long long len=N*N; Slot *a=calloc(len,16),*b=calloc(len,16),*c=calloc(len,16),*c2=calloc(len,16);
  for(int i=0;i<len;i++){a[i].n=i%7;b[i].n=i%5;}
  for(int r=0;r<3;r++){ for(int i=0;i<len;i++)c[i].n=c2[i].n=0;
    double t0=now(); double x=run_double(a,b,c,len); double t1=now(); double y=run_exact(a,b,c2,len); double t2=now();
    printf("double index %.2f ms, exact integer index %.2f ms (%s)\n",t1-t0,t2-t1,x==y?"same":"DIFF"); } }
