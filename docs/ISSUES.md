# Open issues

- **`driver::tests::a_step_and_a_wait_wait_long_work_out_within_their_bounds` failed once on the
  Linux CI** (`crates/darkroom/src/driver/tests.rs`), at `b4d559ec6`, which changes no code of the
  driver. The first `wait_run`, of 20 ms with a slow preview published just before it, returned
  something other than `RunTimeout`; the assert does not print what. The same commit passed on
  Windows and in the local gate. The cause is not known.
- **LibRaw counts data errors from several threads without a lock**
  (`crates/libraw/LibRaw/src/utils/utils_libraw.cpp`, `LibRaw::derror`). ThreadSanitizer reports it
  on a RAF damaged in several strips: each strip's worker reads and raises the plain integer
  `data_error`. It is upstream code, and its own OpenMP build does the same. The file is refused
  either way; the data error may be reported more than once.
