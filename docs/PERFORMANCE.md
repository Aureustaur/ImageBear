# Stroke Latency

How long one pointer sample takes to become paint, and what one dab costs, measured by
`crates/editor-core/tests/stroke_latency.rs`. The numbers recorded here were taken before any
optimisation work, so a later change can be compared against something real instead of a guess.

Two brushes are measured with the same harness: a textured charcoal brush, and a wide fur brush on
the bristle tip.

## Running it

```bash
make bench
# or, equivalently
cargo test --release --offline -p imagebear-editor-core --test stroke_latency -- --ignored --nocapture
```

The test is `#[ignore]`d and reports numbers instead of asserting, so it never runs in `make gate`.
Run it in a release build only: a debug build is many times slower and describes nothing a painter
would feel.

## What is measured

- Canvas: 2480 x 3508 (A4 at 300 dpi, 8.7 Mpx), white background.
- Charcoal brush: diameter 48, hardness 0.60, flow 0.80, spacing 0.12, Charcoal tip, texture 0.85,
  scatter 0.35, no smoothing, no pressure. Scatter and grain are the per-pixel costs a realistic
  brush adds on top of the dab mask, so they are both switched on.
- Fur brush: diameter 48, hardness 0.50, flow 0.80, spacing 0.06, Bristle tip, 12 hairs, coverage
  0.70, curl 1.00, strand length 1.20, taper 1.00. Same 48 px footprint as the charcoal brush, so
  the two rows describe the same size of stroke; the bristle arm adds a per-pixel hair hash and a
  running dash index, which is the cost a fur brush lives or dies by.
- `first dab`: `StrokeSession::begin` on an empty page.
- `per sample`: one `continue_to` call along a 600-sample meander across the page, which is what
  the UI thread pays for each pointer event.
- `stroke total`: all 600 samples, with `finish` outside the timed section.
- `per dab`: 300 independent `dab_at` calls at separate spots, so the cost is the dab itself and
  not the path walking around it.
- `idle sample`: 600 one-pixel moves, too short to stamp a dab, which isolates the per-sample
  dispatch overhead.

Everything is single-threaded. Tile allocation on first touch is included, so this is the worst
case an artist meets at the start of a stroke on a fresh page.

## Baseline

Three consecutive runs on the machine below. All times in milliseconds.

| run | first dab | per sample mean | p50 | p95 | max | stroke total | per dab mean | per dab p95 | idle sample mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 0.136 | 0.271 | 0.270 | 0.574 | 1.313 | 162.9 | 0.092 | 0.189 | 0.011 |
| 2 | 0.366 | 0.239 | 0.259 | 0.411 | 2.008 | 143.5 | 0.095 | 0.206 | 0.021 |
| 3 | 0.124 | 0.311 | 0.273 | 0.801 | 1.272 | 186.8 | 0.080 | 0.184 | 0.010 |

Machine: AMD Ryzen AI 9 HX 370 (8+16 cores), 30 GiB RAM, Linux 6.18 (CachyOS), rustc 1.100.1,
release build. Run-to-run spread is about 20 percent, mostly allocator and scheduler noise, so
treat any difference smaller than that as noise.

## Wide fur brush (bristle)

The same harness, diameter 48, 12 hairs, spacing 0.06, on the same machine and page.

| run | first dab | per sample mean | p50 | p95 | max | stroke total | per dab mean | per dab p95 | idle sample mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 0.118 | 0.927 | 0.954 | 1.874 | 3.264 | 556.3 | 0.110 | 0.182 | 0.032 |
| 2 | 0.149 | 1.360 | 1.421 | 2.366 | 15.930 | 816.2 | 0.142 | 0.228 | 0.047 |
| 3 | 0.112 | 0.917 | 0.914 | 1.861 | 2.849 | 550.5 | 0.105 | 0.171 | 0.093 |

These rows measured a Bristle tip whose dab only painted half its pixels: the arm multiplied the
alpha by a signed across-hair coordinate, so everything on one side of the hair axis came out
negative and was clamped away. The rows below, taken after that was fixed, describe the brush as it
now ships. The old ones are kept because they were a real measurement of the old code, not because
they are comparable.

The charcoal baseline was re-measured in the same session for comparison: per sample mean 0.267 and
0.282 ms, stroke total 160.3 and 169.5 ms, which is inside the recorded spread, so the two sets are
comparable. The fur numbers are noisier than the charcoal ones: the second run is about 45 percent
above the other two, mostly a single 15.9 ms maximum that no other run shows, so take the mean as
0.9 to 1.4 ms rather than a single figure. The idle-sample figure moved between runs for the same
reason (0.032 to 0.093 ms).

## Wide fur brush, after the falloff fix

Same harness and same brush, on the code that paints a whole dab. Three runs on the same machine.
All times in milliseconds.

| run | first dab | per sample mean | p50 | p95 | max | stroke total | per dab mean | per dab p95 | idle sample mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 0.159 | 1.212 | 1.251 | 2.262 | 4.025 | 727.5 | 0.155 | 0.296 | 0.059 |
| 2 | 0.207 | 1.459 | 1.430 | 2.760 | 5.367 | 875.6 | 0.189 | 0.301 | 0.065 |
| 3 | 0.120 | 1.225 | 1.208 | 2.405 | 3.847 | 734.8 | 0.130 | 0.233 | 0.045 |

The charcoal baseline re-measured in the same session: per sample mean 0.292, 0.336 and 0.299 ms,
stroke totals 174.9, 201.7 and 179.2 ms, so this machine is running where it ran before and the sets
are comparable.

What the fix cost: a sample went from 0.9-1.4 ms to 1.2-1.5 ms, a dab from about 0.11 ms to
0.13-0.19 ms, and the stroke from about 550-820 ms to 730-880 ms. Painting the second half of every
dab is real work: those pixels now carry alpha, so they go through the blend and the accumulation
instead of being clamped to nothing. The wide fur brush is about four times the cost of the charcoal
brush per sample rather than three and a half, and it still absorbs 685 to 825 samples per second,
four to five times what a pen reports, with a p95 of 2.3-2.8 ms inside a 16.7 ms frame.

The shape of the cost has not changed, so the earlier reading still applies: two dabs per sample from
spacing 0.06, and a per-pixel hair hash on top, with spacing the dial to turn.

## Reading it

- These bullets read the two baseline sets above. The fur numbers in them are superseded by the
  section above this one, which measures the brush after the falloff fix; where the two disagree,
  the newer section is the one to believe.
- One sample at 0.24 to 0.31 ms sits well inside a 16.7 ms frame at 60 Hz. The app's compositing
  and texture upload are separate costs this measurement does not include.
- At the mean, the engine absorbs 3,200 to 4,200 samples per second, several times what a tablet
  reports.
- A sample that stamps no dab costs 0.01 to 0.02 ms, so almost all of the per-sample time is the
  dab itself. On this path a 5.76 px dab step works out to roughly two to three dabs per sample,
  and 2.75 x 0.09 ms accounts for the measured per-sample cost.
- The single-digit millisecond maxima are first-touch page faults and allocator growth on a fresh
  page, not steady-state work.
- The wide fur brush costs about 3.5 times a textured charcoal brush per sample (0.9 to 1.4 ms
  against 0.24 to 0.31 ms), yet paints 264,000 pixels where the charcoal brush paints 749,000: the
  cost is per pixel, not per stroke. That still fits a 60 Hz frame with room for the rest of the
  app, and 735 to 1,090 samples per second is 4 to 7 times a pen's report rate, so a wide fur brush
  is not a latency complaint at this size on this machine.
- The extra per-pixel cost does not show up in the dab: a bristle dab costs the same 0.11 ms as a
  charcoal one. It comes from two places. Spacing 0.06 stamps twice as many dabs per sample as the
  charcoal brush's 0.12, and the bristle arm hashes a hair width and a dash for every pixel of
  every dab instead of multiplying a mask. Doubling the spacing would roughly halve the fur cost
  and is the first dial to turn if a wider brush ever feels slow.
- The fur brush's idle samples cost 0.03 to 0.09 ms against 0.01: preparation the bristle arm does
  per sample (the hair axis and the dash origin) before it knows whether the dab will stamp.

## Keeping it honest

Add a row when you re-measure; do not edit the rows already here. A run that changes behaviour has
to show its numbers next to the baseline, on the same machine, with the same brush.
