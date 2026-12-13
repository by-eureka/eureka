/* Emit a Lean contract using exact dyadics from PETSc's public tableau getter.
   Compile on the pinned real, binary64 build. Pass one TSRK type name. */
#include <petscts.h>
#include <float.h>
#include <math.h>
#include <stdio.h>

#if !defined(PETSC_USE_REAL_DOUBLE) || defined(PETSC_USE_COMPLEX)
#error "This fixture requires a real double-precision PETSc build"
#endif

static int FractionBits(const PetscReal values[], PetscInt n)
{
  int bits = 0;
  for (PetscInt i = 0; i < n; ++i) {
    int exponent;
    if (!isfinite(values[i])) return DBL_MAX_EXP;
    if (values[i] == 0.) continue;
    frexp(values[i], &exponent);
    if (DBL_MANT_DIG - exponent > bits) bits = DBL_MANT_DIG - exponent;
  }
  return bits;
}

static PetscErrorCode PrintRow(const PetscReal values[], PetscInt n, int bits)
{
  PetscFunctionBeginUser;
  putchar('[');
  for (PetscInt i = 0; i < n; ++i) {
    if (i) fputs(", ", stdout);
    const double numerator = ldexp(values[i], bits);
    PetscCheck(isfinite(numerator), PETSC_COMM_SELF, PETSC_ERR_SUP, "Coefficient exceeds binary64 capture range");
    printf("%.0f", numerator);
  }
  putchar(']');
  PetscFunctionReturn(PETSC_SUCCESS);
}

static PetscErrorCode Capture(const char *name)
{
  TS ts;
  const PetscReal *a, *b, *c, *embedded;
  PetscInt s, order;
  PetscBool fsal;
  int bits;

  PetscFunctionBeginUser;
  PetscCall(TSCreate(PETSC_COMM_SELF, &ts));
  PetscCall(TSSetType(ts, TSRK));
  PetscCall(TSRKSetType(ts, name));
  PetscCall(TSRKGetOrder(ts, &order));
  PetscCall(TSRKGetTableau(ts, &s, &a, &b, &c, &embedded, NULL, NULL, &fsal));
  bits = PetscMax(FractionBits(a, s*s), FractionBits(b, s));
  bits = PetscMax(bits, FractionBits(c, s));
  if (embedded) bits = PetscMax(bits, FractionBits(embedded, s));
  PetscCheck(FLT_RADIX == 2 && DBL_MANT_DIG == 53 && bits < DBL_MAX_EXP,
             PETSC_COMM_SELF, PETSC_ERR_SUP, "Expected finite binary64 tableau");
  printf("namespace Method%s\n\n", name);
  printf("def tab : RK.Tableau where\n  scale := %.0f\n  stages := %d\n  a := [", ldexp(1.,bits),(int)s);
  for (PetscInt i = 0; i < s; ++i) {
    if (i) fputs(",\n        ",stdout);
    PetscCall(PrintRow(a + i*s, s, bits));
  }
  fputs("]\n  b := ",stdout); PetscCall(PrintRow(b, s, bits));
  fputs("\n  c := ",stdout); PetscCall(PrintRow(c, s, bits));
  fputs("\n  embedded := ",stdout);
  if (embedded) { fputs("some ",stdout); PetscCall(PrintRow(embedded, s, bits)); }
  else fputs("none",stdout);
  printf("\n  fsal := %s\n\n",fsal ? "true" : "false");
  puts("theorem shape : RK.explicitShape tab = true := by\n  sorry\n");
  printf("theorem primary : RK.moments tab tab.b %d = true := by\n  sorry\n\n",(int)PetscMin(order,3));
  if (embedded) printf("theorem embedded : tab.embedded.any (fun w => RK.moments tab w %d) = true := by\n  sorry\n\n",(int)PetscMin(order-1,3));
  puts("theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by\n  sorry\n");
  printf("end Method%s\n",name);
  PetscCall(TSDestroy(&ts));
  PetscFunctionReturn(PETSC_SUCCESS);
}

int main(int argc, char **argv)
{
  PetscCall(PetscInitialize(&argc, &argv, NULL, NULL));
  PetscCheck(argc == 2, PETSC_COMM_SELF, PETSC_ERR_ARG_WRONG, "Pass one TSRK method name");
  PetscCall(Capture(argv[1]));
  PetscCall(PetscFinalize());
  return 0;
}
