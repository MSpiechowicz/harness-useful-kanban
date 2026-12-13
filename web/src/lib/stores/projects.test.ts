import { afterEach, describe, expect, it, vi } from 'vitest';

import { jsonResponse, project } from '$lib/testing/fixtures';

import { projects } from './projects.svelte';

afterEach(() => {
  projects.reset();
  vi.unstubAllGlobals();
});

describe('projects store', () => {
  it('loads the projects once and labels tickets only when there are several', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse([project(1, { name: 'app' })])));

    await projects.load();

    expect(projects.loaded).toBe(true);
    expect(projects.several).toBe(false);
    expect(projects.labelOf(1)).toBeNull();

    projects.set([project(1, { name: 'app' }), project(2, { name: 'docs' })]);

    expect(projects.several).toBe(true);
    expect(projects.labelOf(2)).toBe('docs');
    expect(projects.labelOf(null)).toBeNull();
    expect(projects.labelOf(99)).toBeNull();
  });

  it('keeps an empty list when the daemon answers something that is not a list', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => jsonResponse({ theme: 'system', columns: {} })));

    await projects.load();

    expect(projects.list).toEqual([]);
  });
});
