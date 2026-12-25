/** Chart.js text colours and size, taken from the app theme so axis and legend text is UI text. */
export interface ChartTheme {
  tick: string
  grid: string
  warning: string
  fontSize: number
}

/** Base size of chart text: the app's 13px body step, before the Settings › General text scale. */
export const CHART_FONT_PX = 13

/**
 * `readVar` returns a CSS custom property (an HSL triplet, as `main.css` uses with `hsl(var(--x))`).
 * `scale` is `--app-text-scale`; empty / invalid means the default size.
 */
export function chartTheme(readVar: (name: string) => string, scale: number | string): ChartTheme {
  const s = Number(scale)
  const k = Number.isFinite(s) && s > 0 ? s : 1
  const hsl = (name: string, alpha?: number): string => {
    const v = readVar(name).trim()
    return alpha === undefined ? `hsl(${v})` : `hsl(${v} / ${alpha})`
  }
  return {
    tick: hsl('--muted-foreground'),
    // Full-strength border lines would compete with the bars; keep the grid faint.
    grid: hsl('--border', 0.6),
    warning: hsl('--warning'),
    fontSize: CHART_FONT_PX * k,
  }
}

/** Lets the caller skip a new options object (a full chart update) when nothing it reads changed. */
export function sameChartTheme(a: ChartTheme, b: ChartTheme): boolean {
  return a.tick === b.tick && a.grid === b.grid && a.warning === b.warning && a.fontSize === b.fontSize
}
