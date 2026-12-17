import { describe, expect, it } from 'vitest'
import { lineForTop, monotonic, topForLine } from './scrollSync'

const anchors = [
  { line: 1, top: 0 },
  { line: 5, top: 100 },
  { line: 9, top: 300 },
]

describe('scroll sync between source and preview', () => {
  it('interpolates inside a block in both directions, and the two are inverse', () => {
    expect(topForLine(anchors, 3)).toBe(50)
    expect(topForLine(anchors, 7)).toBe(200)
    expect(lineForTop(anchors, 200)).toBe(7)
    for (const line of [1, 2.5, 5, 8.25]) expect(lineForTop(anchors, topForLine(anchors, line))).toBeCloseTo(line)
  })

  it('clamps past the last block and before the first', () => {
    expect(topForLine(anchors, 40)).toBe(300)
    expect(lineForTop(anchors, 999)).toBe(9)
    expect(topForLine([{ line: 5, top: 80 }], 3)).toBe(40)
    expect(lineForTop([], 50)).toBe(1)
  })

  it('ignores anchors that go backwards on screen', () => {
    expect(monotonic([{ line: 3, top: 50 }, { line: 1, top: 0 }, { line: 4, top: 20 }])).toEqual([
      { line: 1, top: 0 },
      { line: 3, top: 50 },
    ])
  })
})
