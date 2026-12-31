# What glass bars cost a frame

2026-12-31, on a laptop's integrated GPU, `editor_frame/gpu` of `bench.darkroom` at
the bench's surface and scale, `bench` profile, two runs of each binary in turn.

| Case | Solid pills | Four glass bars |
|---|---|---|
| `pan` | 0.683 ms | 1.276 ms |
| `drag` | 0.578 ms | 0.578 ms |

- A bar's blur costs about 0.15 ms of a frame that repaints what lies under it, and nothing where
  the change is elsewhere: a dragged node repaints its own rect.
- Three bars, what the default window shows, come to about 0.45 ms by the same figures.
