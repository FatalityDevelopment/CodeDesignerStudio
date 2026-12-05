import { describe, expect, it } from 'vitest';
import { CASE_ASPECT, coverAspect } from './gameCover';

describe('a cover box', () => {
  it('takes the picture\'s own shape: a PS2 case tall, a DS box nearly square', () => {
    expect(coverAspect(418, 594)).toBeCloseTo(0.704, 3);
    expect(coverAspect(500, 450)).toBeCloseTo(1.111, 3);
  });

  it('is kept between a very tall case and a wide one', () => {
    expect(coverAspect(100, 1000)).toBe(0.5);
    expect(coverAspect(1000, 100)).toBe(1.6);
  });

  it('is a PS2 case before a picture has a size', () => {
    expect(coverAspect(0, 0)).toBe(CASE_ASPECT);
    expect(coverAspect(NaN, 450)).toBe(CASE_ASPECT);
  });
});
