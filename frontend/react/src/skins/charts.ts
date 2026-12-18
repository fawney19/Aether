import { Chart, Filler, type CartesianScaleOptions, type Plugin } from 'chart.js'
import { readPalette } from './palette'

// Keep semantic series colours supplied by each page. Resolve axes, labels,
// grids and tooltips from the current skin on creation and on a theme change.
function belongsToConsole(chart: Chart) {
  return !!chart.canvas?.closest('html[data-console="react"] #gateway-page')
}
const plugin: Plugin = {
  id: 'aetherConsolePalette',
  beforeUpdate(chart) {
    if (!belongsToConsole(chart)) return
    const theme = readPalette()
    if (!theme.text) return
    for (const axis of Object.values(chart.scales)) {
      if (axis.axis !== 'x' && axis.axis !== 'y') continue
      const { ticks, grid, title } = axis.options as CartesianScaleOptions
      if (ticks) ticks.color = theme.text
      if (grid && typeof grid.color !== 'function') grid.color = theme.line
      if (title) title.color = theme.text
    }
    const legend = chart.options.plugins?.legend
    if (legend?.labels) legend.labels.color = theme.text
    const tooltip = chart.options.plugins?.tooltip
    if (tooltip) {
      tooltip.titleColor = theme.ink
      tooltip.bodyColor = theme.ink
      tooltip.backgroundColor = theme.panel
      tooltip.borderColor = theme.line
    }
  },
}

export function registerCharts() {
  Chart.register(Filler, plugin)
  return () => Chart.unregister(plugin)
}

export function redrawCharts() {
  for (const chart of Object.values(Chart.instances)) {
    if (belongsToConsole(chart)) chart.update('none')
  }
}
