/* Exercise the modeled paths using the public PETSc API on one rank. */
#include <petscts.h>

static PetscErrorCode CheckControllers(void)
{
  TS        ts;
  TSAdapt   adapt;
  PetscReal dt, times[] = {0, 1};
  PetscBool accept = PETSC_TRUE;

  PetscFunctionBeginUser;
  PetscCall(TSCreate(PETSC_COMM_SELF, &ts));
  PetscCall(TSGetAdapt(ts, &adapt));
  PetscCall(TSAdaptSetType(adapt, TSADAPTCFL));
  PetscCall(TSAdaptSetAlwaysAccept(adapt, PETSC_TRUE));
  PetscCall(TSAdaptSetSafety(adapt, 1., 1.));
  PetscCall(TSSetCFLTimeLocal(ts, 200.));
  PetscCall(TSSetTime(ts, 0.));
  PetscCall(TSSetTimeStep(ts, 1.));
  PetscCall(TSSetMaxTime(ts, 202.));
  PetscCall(TSSetExactFinalTime(ts, TS_EXACTFINALTIME_STEPOVER));
  PetscCall(TSAdaptChoose(adapt, ts, 1., NULL, &dt, &accept));
  PetscCheck(accept && dt == 200., PETSC_COMM_SELF, PETSC_ERR_PLIB, "Expected the unadjusted CFL proposal");
  PetscCall(TSSetExactFinalTime(ts, TS_EXACTFINALTIME_MATCHSTEP));
  PetscCall(TSAdaptChoose(adapt, ts, 1., NULL, &dt, &accept));
  PetscCheck(accept && dt == 201., PETSC_COMM_SELF, PETSC_ERR_PLIB, "Expected the final-time adjustment");
  PetscCall(PetscPrintf(PETSC_COMM_SELF, "CFL 200, MATCHSTEP %g\n", (double)dt));

  PetscCall(TSAdaptSetType(adapt, TSADAPTHISTORY));
  PetscCall(TSSetExactFinalTime(ts, TS_EXACTFINALTIME_STEPOVER));
  for (int reverse = 0; reverse <= 1; ++reverse) {
    PetscCall(TSAdaptHistorySetHistory(adapt, 2, times, (PetscBool)reverse));
    PetscCall(TSAdaptChoose(adapt, ts, 1., NULL, &dt, &accept));
    PetscCheck(accept && dt == 0., PETSC_COMM_SELF, PETSC_ERR_PLIB, "Expected a zero endpoint difference");
    PetscCall(PetscPrintf(PETSC_COMM_SELF, "History reverse=%d, next step %g\n", reverse, (double)dt));
  }
  /* Check the getter after an error which the caller elects to handle. */
  PetscReal      lo, hi;
  PetscErrorCode ierr;
  PetscCall(TSAdaptSetStepLimits(adapt, 1., 4.));
  PetscCall(PetscPushErrorHandler(PetscReturnErrorHandler, NULL));
  ierr = TSAdaptSetStepLimits(adapt, 5., PETSC_CURRENT);
  PetscCall(PetscPopErrorHandler());
  PetscCheck(ierr == PETSC_ERR_ARG_OUTOFRANGE, PETSC_COMM_SELF, PETSC_ERR_PLIB, "Expected an ordering error");
  PetscCall(TSAdaptGetStepLimits(adapt, &lo, &hi));
  PetscCheck(lo == 5. && hi == 4., PETSC_COMM_SELF, PETSC_ERR_PLIB, "Expected the observed stored limits");
  PetscCall(PetscPrintf(PETSC_COMM_SELF, "After rejected limit update, getter returns [%g, %g]\n", (double)lo, (double)hi));
  PetscCall(TSDestroy(&ts));
  PetscFunctionReturn(PETSC_SUCCESS);
}

int main(int argc, char **argv)
{
  PetscCall(PetscInitialize(&argc, &argv, NULL, NULL));
  PetscCall(CheckControllers());
  PetscCall(PetscFinalize());
  return 0;
}
