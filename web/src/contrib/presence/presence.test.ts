import { describe, expect, it } from 'vitest';
import { presenceActivity, presenceMessage } from './presence';

describe('Discord presence', () => {
  const since = 1_700_000_000_000;

  it('shows the game, the console and its cover', () => {
    expect(presenceActivity({
      console: 'PlayStation 2', emulator: 'Ps2Emulator', game: 'SOCOM II: U.S. Navy SEALs', ai: false, since,
      cover: 'https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg',
    })).toEqual({
      details: 'SOCOM II: U.S. Navy SEALs',
      state: 'PlayStation 2',
      assets: {
        large_image: 'https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg',
        large_text: 'SOCOM II: U.S. Navy SEALs · Ps2Emulator',
      },
      timestamps: { start: 1_700_000_000 },
    });
  });

  it('is idle without a game, and says when the AI works', () => {
    const idle = presenceActivity({ console: 'PlayStation 2', ai: true, since });
    expect(idle.details).toBe('Idle');
    expect(idle.state).toBe('PlayStation 2 · AI is working');
    expect(idle.assets).toEqual({ large_image: 'code_designer', large_text: 'Code Designer Studio' });
    // A game without box art shows the logo too.
    expect(presenceActivity({ console: 'PlayStation 2', emulator: 'Ps2Emulator', game: 'SOCOM II', ai: false, since }).assets)
      .toEqual({ large_image: 'code_designer', large_text: 'Code Designer Studio · Ps2Emulator' });
    expect(presenceActivity({ ai: false, since }).state).toBe('No emulator running');
    expect(presenceActivity({ ai: true, since }).state).toBe('AI is working');
  });

  it('shows the logo beside a cover only when asked', () => {
    const cover = 'https://example.com/c.jpg';
    expect(presenceActivity({ game: 'SOCOM II', cover, ai: false, since, logo: true }).assets).toEqual({
      large_image: cover, large_text: 'SOCOM II', small_image: 'code_designer', small_text: 'Code Designer Studio',
    });
  });

  it('keeps text within what Discord takes', () => {
    const a = presenceActivity({ game: 'x'.repeat(300), ai: false, since });
    expect((a.details as string).length).toBe(128);
    expect(presenceActivity({ game: 'Q', ai: false, since }).details).toHaveLength(2);
  });

  it('tells the desktop app the application, then the activity or nothing', () => {
    expect(presenceMessage('123456', null)).toBe('123456\n');
    expect(presenceMessage('123456', { details: 'Idle' })).toBe('123456\n{"details":"Idle"}');
  });
});
