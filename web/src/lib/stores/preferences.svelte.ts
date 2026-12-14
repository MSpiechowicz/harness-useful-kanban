import { api } from '$lib/api/client';
import { BOARD_VIEWS, type BoardView, type ColumnStyle, type ThemePref } from '$lib/api/types';
import { columnStyle } from '$lib/columnStyle';
import { readCachedTheme, writeCachedTheme } from '$lib/design/theme.svelte';

const BOARD_VIEW_CACHE_KEY = 'board-view';

function isBoardView(value: unknown): value is BoardView {
  return BOARD_VIEWS.includes(value as BoardView);
}

/** The last board view seen, kept in localStorage for the first paint; anything unknown is classic. */
export function readCachedBoardView(): BoardView {
  try {
    const cached = localStorage.getItem(BOARD_VIEW_CACHE_KEY);

    return isBoardView(cached) ? cached : 'classic';
  } catch {
    return 'classic';
  }
}

function writeCachedBoardView(view: BoardView): void {
  try {
    localStorage.setItem(BOARD_VIEW_CACHE_KEY, view);
  } catch {
    // Storage can be blocked; the server copy still wins on the next sign-in.
  }
}

class PreferencesStore {
  /** The board layout; classic is the default and what an unknown value falls back to. */
  boardView = $state<BoardView>(readCachedBoardView());
  /** Starts from the localStorage cache so the first paint is right before the server answers. */
  theme = $state<ThemePref>(readCachedTheme());
  /** The columns the user restyled, by column id; a column that is not here wears its default. */
  columns = $state<Record<string, ColumnStyle>>({});
  error = $state<string | null>(null);

  async load(): Promise<void> {
    const preferences = await api.preferences();

    this.theme = preferences.theme;
    this.boardView = isBoardView(preferences.board_view) ? preferences.board_view : 'classic';
    this.confirmedBoardView = this.boardView;
    writeCachedBoardView(this.boardView);
    this.columns = preferences.columns ?? {};
    this.confirmedColumns = this.columns;
    writeCachedTheme(preferences.theme);
  }

  /** Forgets the column styles, as before the first load (sign-out, tests). */
  resetColumns(): void {
    this.columns = {};
    this.confirmedColumns = {};
    this.error = null;
  }

  /** The style a column is drawn with: the user's override, else the default. */
  styleOf(id: string): ColumnStyle {
    return columnStyle(id, this.columns);
  }

  /** Applies the choice at once and saves it; a failed save puts the previous choice back. */
  async setTheme(theme: ThemePref): Promise<void> {
    const previous = this.theme;

    this.error = null;
    this.theme = theme;
    writeCachedTheme(theme);

    try {
      await api.setPreferences({ theme });
    } catch (error) {
      this.theme = previous;
      writeCachedTheme(previous);
      this.error = error instanceof Error ? error.message : 'Could not save the setting.';
    }
  }

  /** The view the server last confirmed: what a failed save falls back to. */
  private confirmedBoardView: BoardView = this.boardView;
  /** The view saves in flight, chained so the server receives them in the order they were made. */
  private viewSaves: Promise<void> = Promise.resolve();
  private latestViewSave = 0;
  private pendingViewSaves = 0;

  /**
   * Switches the board view at once and saves only it. Saves run in order and only the newest decides what is shown
   * when it settles: a failure falls back to the last confirmed view, never over a later choice.
   */
  setBoardView(view: BoardView): Promise<void> {
    if (view === this.boardView) {
      return this.viewSaves;
    }

    if (this.pendingViewSaves === 0) {
      this.confirmedBoardView = this.boardView;
    }

    const save = ++this.latestViewSave;

    this.pendingViewSaves++;

    this.error = null;
    this.boardView = view;
    writeCachedBoardView(view);
    this.viewSaves = this.viewSaves.then(() => this.saveBoardView(view, save));

    return this.viewSaves;
  }

  private async saveBoardView(view: BoardView, save: number): Promise<void> {
    try {
      await this.putBoardView(view, save);
    } finally {
      this.pendingViewSaves--;
    }
  }

  private async putBoardView(view: BoardView, save: number): Promise<void> {
    try {
      await api.setPreferences({ board_view: view });
      this.confirmedBoardView = view;
    } catch (error) {
      if (save === this.latestViewSave) {
        this.boardView = this.confirmedBoardView;
        writeCachedBoardView(this.confirmedBoardView);
        this.error = error instanceof Error ? error.message : 'Could not save the setting.';
      }
    }
  }

  /** The column styles the server last confirmed: what a failed save falls back to. */
  private confirmedColumns: Record<string, ColumnStyle> = {};
  /** The column saves in flight, chained so the server receives them in the order they were made. */
  private columnSaves: Promise<void> = Promise.resolve();
  private latestColumnSave = 0;

  /**
   * Restyles a column (`null` puts its default back) at once and saves the whole map. Saves run one after another, and
   * only the newest one decides what is shown when it settles: a failure falls back to the last confirmed styles, but
   * never overwrites an edit made after it.
   */
  setColumnStyle(id: string, style: ColumnStyle | null): Promise<void> {
    const next = { ...this.columns };

    if (style === null) {
      delete next[id];
    } else {
      next[id] = { icon: style.icon, color: style.color };
    }

    const save = ++this.latestColumnSave;

    this.error = null;
    this.columns = next;
    this.columnSaves = this.columnSaves.then(() => this.saveColumns(next, save));

    return this.columnSaves;
  }

  private async saveColumns(columns: Record<string, ColumnStyle>, save: number): Promise<void> {
    try {
      await api.setPreferences({ theme: this.theme, columns });
      this.confirmedColumns = columns;

      if (save === this.latestColumnSave) {
        this.error = null;
      }
    } catch (error) {
      // An older save that failed says nothing about what is shown now: a newer edit is still on its way.
      if (save === this.latestColumnSave) {
        this.error = error instanceof Error ? error.message : 'Could not save the setting.';
        this.columns = this.confirmedColumns;
      }
    }
  }
}

export const preferences = new PreferencesStore();
