import React from 'react';
import { ChevronLeft } from 'lucide-react';
import type { Slide } from '../types/presentation';
import { StorageService } from '../services/storage';
import { OnlineBibleApiService } from '../services/onlineBibleApi';
import { getLocalizedBookName } from '../lib/bibleLanguages';
import { cn } from '../lib/utils';
import { Button } from './ui/button';

const OLD_TESTAMENT_BOOKS = [
  'Genesis', 'Exodus', 'Leviticus', 'Numbers', 'Deuteronomy', 'Joshua', 'Judges', 'Ruth',
  '1 Samuel', '2 Samuel', '1 Kings', '2 Kings', '1 Chronicles', '2 Chronicles', 'Ezra',
  'Nehemiah', 'Esther', 'Job', 'Psalms', 'Proverbs', 'Ecclesiastes', 'Song of Solomon',
  'Isaiah', 'Jeremiah', 'Lamentations', 'Ezekiel', 'Daniel', 'Hosea', 'Joel', 'Amos',
  'Obadiah', 'Jonah', 'Micah', 'Nahum', 'Habakkuk', 'Zephaniah', 'Haggai', 'Zechariah',
  'Malachi'
];

const NEW_TESTAMENT_BOOKS = [
  'Matthew', 'Mark', 'Luke', 'John', 'Acts', 'Romans', '1 Corinthians',
  '2 Corinthians', 'Galatians', 'Ephesians', 'Philippians', 'Colossians', '1 Thessalonians',
  '2 Thessalonians', '1 Timothy', '2 Timothy', 'Titus', 'Philemon', 'Hebrews', 'James',
  '1 Peter', '2 Peter', '1 John', '2 John', '3 John', 'Jude', 'Revelation'
];

export const ALL_BIBLE_BOOKS = [...OLD_TESTAMENT_BOOKS, ...NEW_TESTAMENT_BOOKS];

const CHAPTER_COUNTS: Record<string, number> = {
  Genesis: 50, Exodus: 40, Leviticus: 27, Numbers: 36, Deuteronomy: 34, Joshua: 24, Judges: 21, Ruth: 4,
  '1 Samuel': 31, '2 Samuel': 24, '1 Kings': 22, '2 Kings': 25, '1 Chronicles': 29, '2 Chronicles': 36, Ezra: 10,
  Nehemiah: 13, Esther: 10, Job: 42, Psalms: 150, Psalm: 150, Proverbs: 31, Ecclesiastes: 12, 'Song of Solomon': 8,
  Isaiah: 66, Jeremiah: 52, Lamentations: 5, Ezekiel: 48, Daniel: 12, Hosea: 14, Joel: 3, Amos: 9,
  Obadiah: 1, Jonah: 4, Micah: 7, Nahum: 3, Habakkuk: 3, Zephaniah: 3, Haggai: 2, Zechariah: 14, Malachi: 4,
  Matthew: 28, Mark: 16, Luke: 24, John: 21, Acts: 28, Romans: 16, '1 Corinthians': 16, '2 Corinthians': 13,
  Galatians: 6, Ephesians: 6, Philippians: 4, Colossians: 4, '1 Thessalonians': 5, '2 Thessalonians': 3,
  '1 Timothy': 6, '2 Timothy': 4, Titus: 3, Philemon: 1, Hebrews: 13, James: 5, '1 Peter': 5, '2 Peter': 3,
  '1 John': 5, '2 John': 1, '3 John': 1, Jude: 1, Revelation: 22
};

type Testament = 'old' | 'new' | 'all';
type View = 'books' | 'chapters' | 'verses';

interface BibleBrowserProps {
  translationId: string;
  parallelTranslationId?: string | null;
  wholeChapter: boolean;
  onWholeChapterChange: (value: boolean) => void;
  initialBook?: string;
  initialChapter?: number;
  apiBibleEnabled?: boolean;
  className?: string;
  onSelectionChange?: (book: string, chapter: number) => void;
  onAddChapter: (book: string, chapter: number) => Promise<boolean> | boolean | void;
  onAddVerse: (
    book: string,
    chapter: number,
    verse: number,
    slide?: Slide
  ) => Promise<boolean> | boolean | void;
  /** Creates a normal editable presentation from the selected passage. */
  onCreatePresentation?: (
    book: string,
    chapter: number,
    startVerse: number,
    endVerse: number
  ) => Promise<boolean> | boolean | void;
}

const isNewTestamentBook = (book: string) => NEW_TESTAMENT_BOOKS.includes(book);
const TESTAMENT_TABS: Array<{ id: Testament; label: string; books: string[] }> = [
  { id: 'old', label: 'Old Testament', books: OLD_TESTAMENT_BOOKS },
  { id: 'new', label: 'New Testament', books: NEW_TESTAMENT_BOOKS },
  { id: 'all', label: 'All books', books: ALL_BIBLE_BOOKS }
];

/**
 * Inline book/chapter/verse picker. Selecting a chapter adds the whole chapter
 * immediately when "Whole chapter" is active; otherwise verse numbers are shown
 * and a verse is added with one click.
 */
export const BibleBrowser: React.FC<BibleBrowserProps> = ({
  translationId,
  parallelTranslationId,
  wholeChapter,
  onWholeChapterChange,
  initialBook,
  initialChapter,
  apiBibleEnabled = false,
  className,
  onSelectionChange,
  onAddChapter,
  onAddVerse,
  onCreatePresentation
}) => {
  const startingBook = initialBook || 'Genesis';
  const [testament, setTestament] = React.useState<Testament>(
    isNewTestamentBook(startingBook) ? 'new' : 'old'
  );
  const [selectedBook, setSelectedBook] = React.useState(startingBook);
  const [selectedChapter, setSelectedChapter] = React.useState(initialChapter || 1);
  const [selectedVerse, setSelectedVerse] = React.useState<number | null>(null);
  const [view, setView] = React.useState<View>('books');
  const [chapterSlides, setChapterSlides] = React.useState<Slide[]>([]);
  const [isLoadingVerses, setIsLoadingVerses] = React.useState(false);
  const [busyKey, setBusyKey] = React.useState<string | null>(null);
  const [notice, setNotice] = React.useState<string | null>(null);
  const requestRef = React.useRef(0);
  const cacheRef = React.useRef(new Map<string, Slide[]>());
  const noticeTimerRef = React.useRef<number | null>(null);

  const books =
    testament === 'old'
      ? OLD_TESTAMENT_BOOKS
      : testament === 'new'
      ? NEW_TESTAMENT_BOOKS
      : ALL_BIBLE_BOOKS;
  const displayBook = (book: string) => getLocalizedBookName(book, translationId);
  const totalChapters = CHAPTER_COUNTS[selectedBook] || 1;

  const showNotice = (message: string) => {
    setNotice(message);
    if (noticeTimerRef.current) window.clearTimeout(noticeTimerRef.current);
    noticeTimerRef.current = window.setTimeout(() => setNotice(null), 1800);
  };

  React.useEffect(
    () => () => {
      if (noticeTimerRef.current) window.clearTimeout(noticeTimerRef.current);
    },
    []
  );

  const selectBook = (book: string) => {
    setSelectedBook(book);
    setSelectedChapter(1);
    setSelectedVerse(null);
    setView('chapters');
    setChapterSlides([]);
    setNotice(null);
    onSelectionChange?.(book, 1);
  };

  const loadChapter = async (chapter: number) => {
    const cacheKey = `${translationId}|${parallelTranslationId || 'none'}|${selectedBook}|${chapter}|${apiBibleEnabled ? 1 : 0}`;
    const cached = cacheRef.current.get(cacheKey);
    if (cached) {
      setChapterSlides(cached);
      setIsLoadingVerses(false);
      return;
    }

    const request = ++requestRef.current;
    setIsLoadingVerses(true);
    setChapterSlides([]);

    try {
      const built = await StorageService.buildBiblePassageSlidesAsync(
        selectedBook,
        chapter,
        1,
        999,
        translationId,
        parallelTranslationId || null
      );
      if (request !== requestRef.current) return;
      if (built?.slides.length) {
        cacheRef.current.set(cacheKey, built.slides);
        setChapterSlides(built.slides);
        return;
      }

      if (apiBibleEnabled) {
        const apiPassage = await OnlineBibleApiService.fetchPassage(
          translationId,
          selectedBook,
          chapter,
          1,
          999
        );
        if (request !== requestRef.current) return;
        if (apiPassage?.verses?.length) {
          const apiSlides: Slide[] = apiPassage.verses.map((verse: any) => ({
            id: `slide-bv-${apiPassage.book}-${apiPassage.chapter}-${verse.number}`,
            title: `${apiPassage.book} ${apiPassage.chapter}:${verse.number}`,
            content: verse.text,
            subtitle: `${apiPassage.book} ${apiPassage.chapter}:${verse.number} (${apiPassage.translation})`,
            sectionLabel: 'Scripture' as const,
            bibleMeta: {
              book: apiPassage.book,
              chapter: apiPassage.chapter,
              verse: verse.number,
              translationId,
              parallelTranslationId: parallelTranslationId || undefined
            }
          }));
          cacheRef.current.set(cacheKey, apiSlides);
          setChapterSlides(apiSlides);
        }
      }
    } catch (error) {
      console.error('Could not load chapter verses:', error);
    } finally {
      if (request === requestRef.current) setIsLoadingVerses(false);
    }
  };

  // If the primary/parallel version changes while verse numbers are open,
  // reload them so a click never adds text from the previous translation.
  React.useEffect(() => {
    if (view !== 'verses') return;
    void loadChapter(selectedChapter);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [translationId, parallelTranslationId]);

  const selectChapter = async (chapter: number) => {
    if (busyKey || isLoadingVerses) return;
    setSelectedChapter(chapter);
    setSelectedVerse(null);
    onSelectionChange?.(selectedBook, chapter);

    if (wholeChapter) {
      setBusyKey(`chapter-${chapter}`);
      try {
        const added = await onAddChapter(selectedBook, chapter);
        showNotice(
          added === false
            ? `Could not add ${displayBook(selectedBook)} ${chapter}`
            : `Added ${displayBook(selectedBook)} ${chapter}`
        );
      } finally {
        setBusyKey(null);
      }
      return;
    }

    setView('verses');
    await loadChapter(chapter);
  };

  const selectVerse = async (verse: number, slide?: Slide) => {
    if (busyKey) return;
    setSelectedVerse(verse);
    setBusyKey(`verse-${verse}`);
    try {
      const added = await onAddVerse(selectedBook, selectedChapter, verse, slide);
      showNotice(
        added === false
          ? `Could not add ${displayBook(selectedBook)} ${selectedChapter}:${verse}`
          : `Added ${displayBook(selectedBook)} ${selectedChapter}:${verse}`
      );
    } finally {
      setBusyKey(null);
    }
  };

  const changeMode = (whole: boolean) => {
    onWholeChapterChange(whole);
    setSelectedVerse(null);
    if (whole && view === 'verses') {
      setView('chapters');
      setChapterSlides([]);
    }
  };

  const canCreatePresentation = Boolean(onCreatePresentation) && view !== 'books' && (
    wholeChapter || (view === 'verses' && selectedVerse !== null)
  );
  const createPresentation = async () => {
    if (!onCreatePresentation || !canCreatePresentation) return;
    const first = wholeChapter ? 1 : (selectedVerse as number);
    const last = wholeChapter ? 999 : (selectedVerse as number);
    setBusyKey('presentation');
    try {
      const created = await onCreatePresentation(selectedBook, selectedChapter, first, last);
      showNotice(
        created === false
          ? `Could not create a presentation from ${displayBook(selectedBook)} ${selectedChapter}`
          : `Created presentation from ${displayBook(selectedBook)} ${selectedChapter}`
      );
    } finally {
      setBusyKey(null);
    }
  };
  const presentationHint =
    view === 'books'
      ? 'Choose a book and chapter first.'
      : wholeChapter
      ? 'One presentation slide per verse in this chapter.'
      : selectedVerse !== null
      ? `One slide from verse ${selectedVerse}.`
      : 'Choose a verse first (in Verses mode).';

  const chapterRows = Math.min(18, Math.max(1, totalChapters));
  const chapters = Array.from({ length: totalChapters }, (_, index) => index + 1);
  const verseNumbers = React.useMemo(() => {
    const seen = new Set<number>();
    return chapterSlides
      .map((slide, index) => slide.bibleMeta?.verse ?? index + 1)
      .filter(verse => {
        if (seen.has(verse)) return false;
        seen.add(verse);
        return true;
      })
      .sort((a, b) => a - b);
  }, [chapterSlides]);
  const verseRows = Math.min(18, Math.max(1, verseNumbers.length));

  return (
    <div className={cn('flex min-h-0 flex-col gap-1.5', className)}>
      <div className="flex min-h-7 items-center gap-1.5">
        {view === 'books' ? (
          <div className="flex min-w-0 flex-1 rounded-md border border-border bg-background/60 p-0.5">
            {TESTAMENT_TABS.map(tab => (
              <button
                key={tab.id}
                type="button"
                onClick={() => {
                  setTestament(tab.id);
                  setView('books');
                  setSelectedVerse(null);
                  setChapterSlides([]);
                  setNotice(null);
                }}
                aria-pressed={testament === tab.id}
                className={cn(
                  'flex min-w-0 flex-1 items-center justify-center gap-1 rounded-sm px-1 py-1 text-[10px] font-medium transition-colors',
                  testament === tab.id
                    ? 'bg-accent text-accent-foreground'
                    : 'text-muted-foreground hover:text-foreground'
                )}
              >
                {tab.label}
                <span className="tabular text-[9px] opacity-70">{tab.books.length}</span>
              </button>
            ))}
          </div>
        ) : (
          <button
            type="button"
            onClick={() => {
              if (view === 'verses') {
                setView('chapters');
                setChapterSlides([]);
              } else {
                setView('books');
              }
              setNotice(null);
            }}
            className="flex min-w-0 flex-1 items-center gap-1 rounded-md border border-border bg-background/60 px-1.5 py-1 text-left text-[11px] font-medium text-foreground transition-colors hover:bg-accent/60"
          >
            <ChevronLeft className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate">
              {view === 'verses' ? 'Chapters' : 'Books'}
            </span>
            <span className="ml-auto truncate text-2xs text-muted-foreground">
              {displayBook(selectedBook)}
              {view === 'verses' ? ` ${selectedChapter}` : ''}
            </span>
          </button>
        )}
      </div>

      <div className="flex min-h-7 items-center justify-between gap-1.5">
        <div className="inline-flex min-w-0 rounded-md border border-border bg-background/60 p-0.5">
          <button
            type="button"
            onClick={() => changeMode(true)}
            aria-pressed={wholeChapter}
            className={cn(
              'rounded-sm px-1.5 py-1 text-[10px] font-medium transition-colors',
              wholeChapter
                ? 'bg-accent text-accent-foreground'
                : 'text-muted-foreground hover:text-foreground'
            )}
          >
            Whole chapter
          </button>
          <button
            type="button"
            onClick={() => changeMode(false)}
            aria-pressed={!wholeChapter}
            className={cn(
              'rounded-sm px-1.5 py-1 text-[10px] font-medium transition-colors',
              !wholeChapter
                ? 'bg-accent text-accent-foreground'
                : 'text-muted-foreground hover:text-foreground'
            )}
          >
            Verses
          </button>
        </div>
        {notice ? (
          <span
            className="min-w-0 truncate text-[10px] text-success"
            role="status"
            title={notice}
          >
            {notice}
          </span>
        ) : (
          <span className="truncate text-[10px] text-muted-foreground">
            {view === 'books'
              ? 'Tap a book'
              : view === 'chapters'
              ? wholeChapter
                ? 'Tap a chapter to add'
                : 'Tap a chapter for verses'
              : 'Tap a verse to add'}
          </span>
        )}
      </div>

      {view === 'books' && (
        <div
          className="grid min-h-0 flex-1 gap-1 overflow-y-auto"
          style={{
            gridTemplateColumns: 'repeat(auto-fit, minmax(88px, 1fr))',
            gridAutoRows: 'minmax(1.25rem, 1fr)'
          }}
        >
          {books.map(book => {
            const label = displayBook(book);
            return (
              <button
                key={book}
                type="button"
                onClick={() => selectBook(book)}
                title={label}
                className={cn(
                  'flex min-h-0 items-center justify-center truncate rounded-sm border px-1 text-[10px] font-medium leading-tight transition-colors',
                  selectedBook === book
                    ? 'border-live/60 bg-accent text-accent-foreground'
                    : 'border-border/70 bg-card/40 text-foreground/90 hover:bg-accent/70'
                )}
              >
                {label}
              </button>
            );
          })}
        </div>
      )}

      {view === 'chapters' && (
        <div
          className="grid min-h-0 flex-1 content-start gap-0.5 overflow-y-auto"
          style={{
            gridAutoFlow: 'column',
            gridTemplateRows: `repeat(${chapterRows}, 1.5rem)`,
            gridAutoColumns: 'minmax(1.25rem, 1fr)'
          }}
        >
          {chapters.map(chapter => {
            const isBusy = busyKey === `chapter-${chapter}`;
            return (
              <button
                key={chapter}
                type="button"
                onClick={() => void selectChapter(chapter)}
                disabled={!!busyKey || isLoadingVerses}
                aria-pressed={selectedChapter === chapter}
                className={cn(
                  'tabular flex min-h-0 items-center justify-center rounded-sm border text-[11px] transition-colors disabled:opacity-60',
                  selectedChapter === chapter
                    ? 'border-live/60 bg-accent text-accent-foreground'
                    : 'border-border/70 bg-card/40 text-foreground/90 hover:bg-accent/70',
                  isBusy && 'animate-pulse'
                )}
              >
                {chapter}
              </button>
            );
          })}
        </div>
      )}

      {view === 'verses' && (
        <div className="flex min-h-0 flex-1 flex-col gap-1">
          {isLoadingVerses ? (
            <div className="flex flex-1 items-center justify-center text-2xs text-muted-foreground">
              Loading verses…
            </div>
          ) : verseNumbers.length === 0 ? (
            <div className="flex flex-1 items-center justify-center px-2 text-center text-2xs text-muted-foreground">
              No verses found for {displayBook(selectedBook)} {selectedChapter}.
            </div>
          ) : (
            <div
              className="grid min-h-0 flex-1 content-start gap-0.5 overflow-y-auto"
              style={{
                gridAutoFlow: 'column',
                gridTemplateRows: `repeat(${verseRows}, 1.5rem)`,
                gridAutoColumns: 'minmax(1.25rem, 1fr)'
              }}
            >
              {verseNumbers.map(verse => {
                const slide = chapterSlides.find(
                  item => (item.bibleMeta?.verse ?? 0) === verse
                );
                const isBusy = busyKey === `verse-${verse}`;
                return (
                  <button
                    key={verse}
                    type="button"
                    onClick={() => void selectVerse(verse, slide)}
                    disabled={!!busyKey}
                    title={`Add ${displayBook(selectedBook)} ${selectedChapter}:${verse}`}
                    className={cn(
                      'tabular flex min-h-0 items-center justify-center rounded-sm border border-border/70 bg-card/40 text-[11px] text-foreground/90 transition-colors hover:bg-accent/70 disabled:opacity-60',
                      isBusy && 'border-live/60 bg-accent text-accent-foreground animate-pulse'
                    )}
                  >
                    {verse}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

      {onCreatePresentation && (
        <div className="flex min-h-7 items-center justify-between gap-2 border-t border-border/60 pt-1">
          <span className="min-w-0 text-[10px] leading-tight text-muted-foreground">
            {presentationHint}
          </span>
          <Button
            size="xs"
            variant="outline"
            className="h-7 shrink-0 px-2 text-[10px]"
            disabled={!canCreatePresentation || !!busyKey}
            onClick={() => void createPresentation()}
          >
            {busyKey === 'presentation' ? 'Creating…' : 'Make presentation'}
          </Button>
        </div>
      )}
    </div>
  );
};
