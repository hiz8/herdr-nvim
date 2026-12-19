// The button's colors over a program's own background (`#rrggbb`), which the
// app's `sheet-pane` header shows through: black or white, whichever
// contrasts more (as that header picks its ink), and its tints.

export function inkOn(background) {
  const rgb = [1, 3, 5].map((i) => parseInt(background.slice(i, i + 2), 16));
  const linear = (c) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
  const light = 0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2]);
  const ink = (light + 0.05) / 0.05 >= 1.05 / (light + 0.05) ? 0 : 255;
  const mix = (weight) => "#" + rgb.map((c) => Math.round(c + (ink - c) * weight).toString(16).padStart(2, "0")).join("");
  return { foreground: mix(1), border: mix(0.3), hover: mix(0.12) };
}
