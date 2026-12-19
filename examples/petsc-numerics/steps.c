/* Fixed-step checks of the public integration path on the captured build. */
#include <petscts.h>
#include <math.h>
#include <stdio.h>

static PetscErrorCode RHS(TS ts, PetscReal t, Vec y, Vec f, PetscCtx context)
{
  const int degree = *(int *)context;
  (void)ts;
  (void)y;
  return VecSet(f, degree == 0 ? 1. : degree == 1 ? t : t*t);
}

static PetscErrorCode Step(const char *name, int degree, PetscInt *order)
{
  TS ts;
  TSAdapt adapt;
  Vec y;
  const PetscScalar *v;
  PetscReal err, t;

  PetscFunctionBeginUser;
  PetscCall(TSCreate(PETSC_COMM_SELF, &ts));
  PetscCall(TSSetType(ts, TSRK));
  PetscCall(TSRKSetType(ts, name));
  PetscCall(TSRKGetOrder(ts, order));
  PetscCall(TSGetAdapt(ts, &adapt));
  PetscCall(TSAdaptSetType(adapt, TSADAPTNONE));
  PetscCall(VecCreateSeq(PETSC_COMM_SELF, 1, &y));
  PetscCall(VecSet(y, 0.));
  PetscCall(TSSetSolution(ts, y));
  PetscCall(TSSetRHSFunction(ts, NULL, RHS, &degree));
  PetscCall(TSSetTime(ts, 0.));
  PetscCall(TSSetMaxSteps(ts, 1));
  PetscCall(TSSetTimeStep(ts, 1.));
  PetscCall(TSStep(ts));
  PetscCall(TSGetTime(ts, &t));
  PetscCall(VecGetArrayRead(y, &v));
  err = PetscAbsReal(PetscRealPart(v[0]) - 1./(degree+1));
  printf("%s,%d,%.17g,%.17g\n", name, degree, (double)PetscRealPart(v[0]), (double)err);
  PetscCall(VecRestoreArrayRead(y, &v));
  PetscCheck(t == 1. && err <= 0x1p-40, PETSC_COMM_SELF, PETSC_ERR_PLIB, "One-step moment outside tolerance");
  PetscCall(TSDestroy(&ts));
  PetscCall(VecDestroy(&y));
  PetscFunctionReturn(PETSC_SUCCESS);
}

int main(int argc, char **argv)
{
  PetscInt order;
  PetscCall(PetscInitialize(&argc, &argv, NULL, NULL));
  PetscCheck(argc >= 2, PETSC_COMM_SELF, PETSC_ERR_ARG_WRONG, "Pass one or more TSRK method names");
  puts("method,degree,value,absolute_error_from_rounded_reference");
  for (int i = 1; i < argc; ++i) {
    PetscCall(Step(argv[i], 0, &order));
    for (int d = 1; d < PetscMin(order, 3); ++d) PetscCall(Step(argv[i], d, &order));
  }
  PetscCall(PetscFinalize());
  return 0;
}
