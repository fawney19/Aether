import type { Skin } from '../types'

export default {
  id: 'panorama',
  title: '山景',
  subtitle: '层叠远山 · 动态天幕',
  order: 1,
  sample: ['#17263d', '#eeb9a1', '#9ccaff'],
  header: 'panorama',
  common: { 'r-panel': '15px', 'r-control': '9px', 'nav-radius': '9px' },
  dark: { 'nav-active': '#1c2c43', 'nav-text': '#bbdafe' },
  light: { 'nav-active': '#e1eef8', 'nav-text': '#154d73' },
} satisfies Skin
