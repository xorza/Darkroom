# Open issues

- **`driver::tests::a_step_and_a_wait_wait_long_work_out_within_their_bounds` fails now and then on
  CI** (`crates/darkroom/src/driver/tests.rs`). First on Linux at `b4d559ec6`, which changes no code
  of the driver. The first `wait_run`, of 20 ms with a slow preview published just before it,
  returned something other than `RunTimeout`; the assert does not print what. The same commit passed
  on Windows and in the local gate. It failed again on the Windows CI at `b22c44466`, which changes
  no code of the driver either, at another assert: `settle_in` with a bound of 20 ms, the slow
  preview still unfinished, returned something other than `UnsettledInTime`, or waited less than the
  bound. The cause is not known.
