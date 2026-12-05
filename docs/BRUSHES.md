# Brush presets

The house presets live in `BUILTIN_BRUSH_PRESETS`, in
`crates/editor-core/src/tools/stroke.rs`. Twenty ship today, every one of them covered by the golden
images described in the README. This page records what a preset is *for*, which the struct cannot
say, and the ink weight it has to keep, which a golden cannot check.

## Fur brushes

Four presets paint with the Bristle tip. They differ in what the tip is asked to do, not just in
size:

| preset | what it is for | diameter | flow | opacity |
| :--- | :--- | ---: | ---: | ---: |
| Fine Fur | Detail work and short strokes: strands fine enough to read at a single hair, with the coat staying separate rather than filling in. | 22 px | 0.47 | 0.47 |
| Long Fur | Hair and mane where the strands are the subject: long dashes, a strong bow along the stroke, and a soft tip that lets the edges of the mass fray. | 76 px | 0.32 | 0.45 |
| Fluff | Soft, scattered fuzz for undercoat, plush, and broken texture. It is the airiest of the four, built to leave gaps rather than a solid band. | 64 px | 0.36 | 0.53 |
| Cross Hatch | A thin angled line for hatching and fine texture work, where the stroke has to stay a line and the hatching does the building up. It sets its own fur dials, square instead of tufted: no curl, hairs closed into a band, long strands, and almost no taper. | 8 px | 0.33 | 0.34 |

## What a retune has to check

These four target **document-scale ink**: what the brush lays down on a real canvas, not on the
thumbnail pages the goldens also keep. That weight is held as a number in
`crates/editor-core/tests/fur_weight.rs`, which paints each preset with the same bend on a
1600 x 1200 page and fails if the ink sum drifts more than three percent from the recorded
constant. There is no update switch: a retune that is meant to change the weight edits the constant
in the same commit.

Three dials move that number, so check it after touching any of them:

- **flow and opacity** are the weight dials. Scale them together to keep a brush's balance of
  buildup against its ceiling, which is what the last fur retune did: the falloff fix doubled what
  each dab laid down, and both dials came down by the same factor until the document ink matched
  what the presets were tuned for.
- **hardness** shapes the tip and is worth roughly a factor of two in ink across its range, since
  the fix made it affect Bristle at all: a harder tip fills further out before it fades. Choose it
  for the edge you want, then re-balance flow and opacity afterwards.

A preset change also moves its golden images, which the golden test will report; the painting app
reads this same table out of the engine, so there is nothing to update on that side.
