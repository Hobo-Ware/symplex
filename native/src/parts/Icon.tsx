import { ArrowLeft, ArrowUpDown, AudioLines, Check, ChevronDown, ChevronRight, Circle, CircleMinus, Clapperboard, Clock, Delete, Film, Gauge, House, Info, LibraryBig, ListFilter, ListVideo, LogOut, Minus, Pause, PictureInPicture2, Play, Plus, RotateCcw, RotateCw, Search, Server, Settings, SkipForward, Space, Star, Subtitles, TableOfContents, Trash2, Tv, User, WifiOff, X, type LucideIcon } from 'lucide-react-native';
import { palette } from '../look/palette';
import { size as sized } from '../look/sizes';

const ICONS = { back: ArrowLeft, check: Check, down: ChevronDown, right: ChevronRight, circle: Circle, trailer: Clapperboard, clock: Clock, film: Film, home: House, info: Info, library: LibraryBig, chapters: TableOfContents, filter: ListFilter, leave: LogOut, pause: Pause, pip: PictureInPicture2, play: Play, rewind: RotateCcw, forward: RotateCw, search: Search, server: Server, settings: Settings, next: SkipForward, star: Star, subtitles: Subtitles, tv: Tv, user: User, offline: WifiOff, close: X, sort: ArrowUpDown, audio: AudioLines, quality: Gauge, remove: Trash2, less: CircleMinus, erase: Delete, space: Space, plus: Plus, minus: Minus, episodes: ListVideo } satisfies Record<string, LucideIcon>;

export type IconName = keyof typeof ICONS;

export function Icon({ name, size = sized(20, 34), color, fill, stroke = 1.9 }: { name: IconName; size?: number; color?: string; fill?: boolean; stroke?: number }) {
  const Shape = ICONS[name];
  const ink = color ?? palette.text;
  return <Shape size={size} color={ink} strokeWidth={stroke} fill={fill ? ink : 'none'} />;
}
