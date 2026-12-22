// Models of list loops: today's 16-byte tagged slots vs packed storage,
// and a double index vs an integer one. Every variant keeps the checks a
// Code program has (kind, bounds, whole index). `clang -O2 -march=native`.
// Results 2026-12-14 in docs/todo/list-loops.md.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
typedef struct { int tag, heap; union { double n; int b; void *p; }; } Slot; // 16 bytes
enum { NUM = 0, BOOL = 2 };
static double now(void){ struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t); return t.tv_sec*1e3+t.tv_nsec/1e6; }
#define WHOLE(d, i) (i = (long long)(d), (double)i == (d))
__attribute__((noinline)) static void fail(void){ fprintf(stderr,"slow path\n"); exit(1); }

// sieve, slots
static long long sieve_slots(long long n){
  Slot *p = malloc((n+1)*sizeof(Slot)); long long len = n+1;
  for (long long i=0;i<=n;i++){ p[i].tag=BOOL; p[i].heap=0; p[i].b=1; }
  p[0].b=p[1].b=0;
  for (double q=2; q*q<=n; q++){ long long qi; if(!WHOLE(q,qi)||qi>=len) fail(); if(p[qi].tag!=BOOL) fail();
    if(p[qi].b) for(double m=q*q; m<=n; m+=q){ long long mi; if(!WHOLE(m,mi)||mi>=len) fail(); if(p[mi].tag!=BOOL||p[mi].heap) fail(); p[mi].b=0; } }
  long long c=0; for(double i=2;i<=n;i++){ long long ii; if(!WHOLE(i,ii)||ii>=len) fail(); if(p[ii].tag!=BOOL) fail(); if(p[ii].b) c++; }
  free(p); return c; }
// sieve, packed: one byte per boolean, kind in the list header
static long long sieve_packed(long long n){
  struct { int kind; long long len; unsigned char *b; } L = { BOOL, n+1, malloc(n+1) };
  memset(L.b,1,n+1); L.b[0]=L.b[1]=0;
  for (double q=2; q*q<=n; q++){ long long qi; if(L.kind!=BOOL||!WHOLE(q,qi)||qi>=L.len) fail();
    if(L.b[qi]) for(double m=q*q; m<=n; m+=q){ long long mi; if(L.kind!=BOOL||!WHOLE(m,mi)||mi>=L.len) fail(); L.b[mi]=0; } }
  long long c=0; for(double i=2;i<=n;i++){ long long ii; if(L.kind!=BOOL||!WHOLE(i,ii)||ii>=L.len) fail(); if(L.b[ii]) c++; }
  free(L.b); return c; }
// threshold, slots vs packed doubles
static double thr_slots(long long n){ Slot *v=malloc(n*sizeof(Slot)); double s=17; for(long long i=0;i<n;i++){v[i].tag=NUM;v[i].heap=0;v[i].n=s;s+=17;if(s>=1024)s-=1024;}
  double r=0; for(int round=0;round<16;round++){ double a=0; for(double i=0;i<n;i++){ long long ii; if(!WHOLE(i,ii)||ii>=n||v[ii].tag!=NUM) fail(); double x=v[ii].n; if(x>512+round)a+=x;} r+=a;} free(v); return r; }
static double thr_packed(long long n){ double *v=malloc(n*8); int kind=NUM; double s=17; for(long long i=0;i<n;i++){v[i]=s;s+=17;if(s>=1024)s-=1024;}
  double r=0; for(int round=0;round<16;round++){ double a=0; for(double i=0;i<n;i++){ long long ii; if(kind!=NUM||!WHOLE(i,ii)||ii>=n) fail(); double x=v[ii]; if(x>512+round)a+=x;} r+=a;} free(v); return r; }
// matrix, slots vs packed
#define N 128
static double mat_slots(void){ Slot *a=calloc(N*N,16),*b=calloc(N*N,16),*c=calloc(N*N,16);
  for(int i=0;i<N;i++)for(int j=0;j<N;j++){a[i*N+j].n=(i+j+1.0)/N;b[i*N+j].n=(i*2+j+1.0)/N;}
  for(double i=0;i<N;i++)for(double k=0;k<N;k++){ long long ai; if(!WHOLE(i*N+k,ai)||ai>=N*N||a[ai].tag!=NUM)fail(); double x=a[ai].n;
    for(double j=0;j<N;j++){ long long ci,bi; if(!WHOLE(i*N+j,ci)||ci>=N*N||!WHOLE(k*N+j,bi)||bi>=N*N||c[ci].tag!=NUM||b[bi].tag!=NUM)fail(); c[ci].n=c[ci].n+x*b[bi].n; } }
  double s=0; for(int i=0;i<N*N;i++)s+=c[i].n; free(a);free(b);free(c); return s; }
static double mat_packed(void){ double *a=calloc(N*N,8),*b=calloc(N*N,8),*c=calloc(N*N,8); int ka=NUM,kb=NUM,kc=NUM;
  for(int i=0;i<N;i++)for(int j=0;j<N;j++){a[i*N+j]=(i+j+1.0)/N;b[i*N+j]=(i*2+j+1.0)/N;}
  for(double i=0;i<N;i++)for(double k=0;k<N;k++){ long long ai; if(ka!=NUM||!WHOLE(i*N+k,ai)||ai>=N*N)fail(); double x=a[ai];
    for(double j=0;j<N;j++){ long long ci,bi; if(kc!=NUM||kb!=NUM||!WHOLE(i*N+j,ci)||ci>=N*N||!WHOLE(k*N+j,bi)||bi>=N*N)fail(); c[ci]=c[ci]+x*b[bi]; } }
  double s=0; for(int i=0;i<N*N;i++)s+=c[i]; free(a);free(b);free(c); return s; }

static double mat_slots_int(void){ Slot *a=calloc(N*N,16),*b=calloc(N*N,16),*c=calloc(N*N,16); long long len=N*N;
  for(int i=0;i<N;i++)for(int j=0;j<N;j++){a[i*N+j].n=(i+j+1.0)/N;b[i*N+j].n=(i*2+j+1.0)/N;}
  for(long long i=0;i<N;i++)for(long long k=0;k<N;k++){ long long ai=i*N+k; if(ai>=len||a[ai].tag!=NUM)fail(); double x=a[ai].n;
    for(long long j=0;j<N;j++){ long long ci=i*N+j,bi=k*N+j; if(ci>=len||bi>=len||c[ci].tag!=NUM||b[bi].tag!=NUM)fail(); c[ci].n=c[ci].n+x*b[bi].n; } }
  double s=0; for(int i=0;i<N*N;i++)s+=c[i].n; free(a);free(b);free(c); return s; }
static double mat_packed_int(void){ double *a=calloc(N*N,8),*b=calloc(N*N,8),*c=calloc(N*N,8); long long len=N*N;
  for(int i=0;i<N;i++)for(int j=0;j<N;j++){a[i*N+j]=(i+j+1.0)/N;b[i*N+j]=(i*2+j+1.0)/N;}
  for(long long i=0;i<N;i++)for(long long k=0;k<N;k++){ long long ai=i*N+k; if(ai>=len)fail(); double x=a[ai];
    for(long long j=0;j<N;j++){ long long ci=i*N+j,bi=k*N+j; if(ci>=len||bi>=len)fail(); c[ci]=c[ci]+x*b[bi]; } }
  double s=0; for(int i=0;i<N*N;i++)s+=c[i]; free(a);free(b);free(c); return s; }
static double thr_packed_int(long long n){ double *v=malloc(n*8); double s=17; for(long long i=0;i<n;i++){v[i]=s;s+=17;if(s>=1024)s-=1024;}
  double r=0; for(int round=0;round<16;round++){ double a=0; for(long long i=0;i<n;i++){ if(i>=n) fail(); double x=v[i]; if(x>512+round)a+=x;} r+=a;} free(v); return r; }
int main(void){
  for(int rep=0;rep<3;rep++){
  double t0=now(); long long c1=sieve_slots(1000000); double t1=now(); long long c2=sieve_packed(1000000); double t2=now();
  double r1=thr_slots(262144); double t3=now(); double r2=thr_packed(262144); double t4=now();
  double m1=mat_slots(); double t5=now(); double m2=mat_packed(); double t6=now();
  if(c1!=78498||c2!=78498||r1!=r2||m1!=m2) return 1;
  double t7=now(); double m3=mat_slots_int(); double t8=now(); double m4=mat_packed_int(); double t9=now(); double r3=thr_packed_int(262144); double t10=now();
  if(m3!=m1||m4!=m1||r3!=r1) return 2;
  printf("int index: matrix slots %.2f packed %.2f, threshold packed %.1f\n",t8-t7,t9-t8,t10-t9);
  printf("sieve slots %.1f packed %.1f | threshold slots %.1f packed %.1f | matrix slots %.2f packed %.2f ms\n",t1-t0,t2-t1,t3-t2,t4-t3,t5-t4,t6-t5);}
}
