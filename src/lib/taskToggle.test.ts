import { describe, expect, it } from 'vitest'
import { checkboxIn, toggledLine } from './taskToggle'

describe('ticking a task line', () => {
  it('flips the box and nothing else', () => {
    expect(toggledLine('- [ ] Send offer ^t-7f3a')).toBe('- [x] Send offer ^t-7f3a')
    expect(toggledLine('  - [X] Check prices')).toBe('  - [ ] Check prices')
    expect(toggledLine('3. [ ] numbered')).toBe('3. [x] numbered')
  })
  it('leaves lines that are not tasks alone', () => {
    expect(toggledLine('- plain item')).toBeNull()
    expect(toggledLine('[ ] not a list')).toBeNull()
    expect(toggledLine('- [-] paused')).toBeNull()
  })
  it('knows where the box is, for a click', () => {
    expect(checkboxIn('  - [ ] x')).toEqual({ from: 4, to: 7, done: false })
    expect(checkboxIn('- [x] x')).toEqual({ from: 2, to: 5, done: true })
  })
})
