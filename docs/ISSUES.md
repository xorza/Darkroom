# Open issues

## Decide

- **Should looking at a node that has a pinned viewer show that viewer?** V, or a click on the
  node's preview, opens the viewer that follows, so a second tab with the same picture covers the
  pinned one and its framing.
  - **Show the pinned viewer (my pick).** No second tab of one picture, and the framing stays. As VS
    Code goes to the tab a file is open in. Cost: two viewers of one node, at two framings, can no
    longer be opened this way.
  - **Keep it.** The viewer that follows always shows the node last asked for. Cost: the pinned tab
    goes behind its own copy.
