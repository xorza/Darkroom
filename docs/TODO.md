- move the macOS `application:openURLs:` hook (`crates/darkroom/src/platform/macos/open_files.rs`) into palantir's winit host as `App::open_files` once palantir moves past winit 0.30 and its `objc2-app-kit` 0.2
- dropping a file on the canvas, once winit 0.31

- redesign the status bar, maybe as a status log: today a standing message hides the running job, the last run's outcome and its Show link, and a long message pushes the counts and memory readout out of the window
- a node that merges mono masters of several filters into a color image, as `Align To` of `Stack Lights` puts them on one grid
- visual node groups
