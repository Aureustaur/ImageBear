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

## The rest of the set

The sixteen presets outside the fur family, in the categories the brush panel groups them by.
Cross Hatch is a Manga brush by category and is listed above with the other Bristle tips.

| preset | category | what it is for | diameter | flow | opacity |
| :--- | :--- | :--- | ---: | ---: | ---: |
| Hard Round | General | The everyday opaque round brush: solid coverage, crisp edge, no build-up. | 24 px | 1.00 | 1.00 |
| Soft Round | General | Soft-edged round for shading, masking and gentle darks. | 36 px | 1.00 | 1.00 |
| Soft Round Pressure | General | A soft round that builds under the pen instead of landing at full strength. | 28 px | 0.45 | 1.00 |
| Airbrush Soft | General | A wide, low-flow airbrush for slow, even build-up over a large area. | 64 px | 0.20 | 0.75 |
| Hard Mechanical | General | A crisp mechanical pencil: hard edge, tight spacing, single-strength marks. | 12 px | 1.00 | 1.00 |
| Flat Calligraphic 45° | Calligraphy | A flat nib held at 45 degrees: broad one way, a hairline the other. | 28 px | 1.00 | 1.00 |
| Chisel Marker | Calligraphy | A chisel-tipped marker, slightly translucent so overlaps darken into bands. | 32 px | 1.00 | 0.85 |
| Chalk Dry Texture | Dry Media | Dry chalk: a grainy surface and coverage that breaks over the grain. | 34 px | 1.00 | 1.00 |
| Charcoal Grain | Dry Media | Charcoal held at an angle, heavy grain, wide enough to smudge with. | 40 px | 1.00 | 1.00 |
| Spatter Stipple | Special | Scattered stipple for spray, dust and loose texture. | 38 px | 1.00 | 1.00 |
| Watercolor Wet Edge | Wet Media | A watercolor wash that pools darker at the rim of the stroke. | 44 px | 0.45 | 0.60 |
| Wet Blend | Wet Media | A soft wet brush that picks up the color it crosses and carries it along. | 42 px | 0.55 | 0.85 |
| Pixel Square (1px) | Pixel | A single-pixel square for clean pixel art. | 1 px | 1.00 | 1.00 |
| Inking Pen | Manga | A fine, fully opaque ink line with a little smoothing to steady the hand. | 6 px | 1.00 | 1.00 |
| Screentone | Manga | Halftone dots laid down in multiply, for manga tone. | 30 px | 0.90 | 0.85 |
| Speed Lines | Manga | A narrow square tip with strong smoothing, for drawn-out speed lines. | 10 px | 1.00 | 1.00 |

## What a fur retune has to check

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
