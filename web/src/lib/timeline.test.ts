import { expect, it } from 'vitest';

import { actorLabel } from './timeline';

it('identifies the PM on automatic moves and comments', () => {
  expect(actorLabel('autopilot')).toBe('PM (autopilot)');
});
