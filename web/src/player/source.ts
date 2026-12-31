import { withToken } from '../lib/api';
import type { Item, Media, Stream } from '../lib/types';

export type Quality = { label: string; note: string; kbps: number; resolution: string } | null;

export const QUALITIES: Exclude<Quality, null>[] = [
  { label: '4K', note: '40 Mbps', kbps: 40000, resolution: '3840x2160' },
  { label: '1080p, high', note: '20 Mbps', kbps: 20000, resolution: '1920x1080' },
  { label: '1080p', note: '8 Mbps', kbps: 8000, resolution: '1920x1080' },
  { label: '720p', note: '4 Mbps', kbps: 4000, resolution: '1280x720' },
  { label: '480p', note: '1.5 Mbps', kbps: 1500, resolution: '854x480' },
  { label: '240p', note: '0.3 Mbps', kbps: 320, resolution: '426x240' },
];

const PICTURE_SUBTITLES = new Set(['pgs', 'vobsub', 'dvd_subtitle', 'hdmv_pgs_subtitle', 'dvb_subtitle']);
export const isPicture = (stream?: Stream) => !!stream && PICTURE_SUBTITLES.has(stream.codec);

const probe = document.createElement('video');
const hex = (n: number) => n.toString(16).padStart(2, '0').toUpperCase();

function videoCodec(stream: Stream) {
  const level = (stream as unknown as { level?: number }).level;
  switch (stream.codec) {
    case 'h264':
      return `avc1.${{ baseline: '42E0', main: '4D40', high: '6400', 'high 10': '6E00' }[stream.profile ?? 'high'] ?? '6400'}${hex(level ?? 41)}`;
    case 'hevc':
      return stream.bitDepth === 10 ? `hvc1.2.4.L${level ?? 153}.B0` : `hvc1.1.6.L${level ?? 120}.B0`;
    case 'av1':
      return `av01.0.${String(level ?? 8).padStart(2, '0')}M.${String(stream.bitDepth ?? 8).padStart(2, '0')}`;
    case 'vp9':
      return stream.bitDepth === 10 ? 'vp09.02.51.10' : 'vp09.00.51.08';
    case 'vp8':
      return 'vp8';
    default:
      return stream.codec;
  }
}

const AUDIO: Record<string, string> = { aac: 'mp4a.40.2', mp3: 'mp4a.69', ac3: 'ac-3', eac3: 'ec-3', opus: 'opus', flac: 'flac', vorbis: 'vorbis' };
const CONTAINERS: Record<string, string> = { mp4: 'video/mp4', mov: 'video/mp4', m4v: 'video/mp4', webm: 'video/webm', mkv: 'video/webm' };

export function canPlayDirectly(media: Media, audio?: Stream) {
  const part = media.Part[0];
  const video = part?.Stream?.find((s) => s.streamType === 1);
  const container = CONTAINERS[media.container ?? ''];
  if (!part || media.Part.length > 1 || !video || !container) return false;
  const tracks = part.Stream?.filter((s) => s.streamType === 2) ?? [];
  if (audio && tracks.length > 1 && audio !== (tracks.find((s) => s.default) ?? tracks[0])) return false;
  if (media.container === 'mkv' && video.codec === 'h264') {
    const heard = !audio || ['aac', 'mp3', 'opus', 'flac', 'vorbis'].includes(audio.codec);
    return 'chrome' in window && heard && (video.bitDepth ?? 8) === 8;
  }
  const codecs = [videoCodec(video), audio ? (AUDIO[audio.codec] ?? audio.codec) : ''].filter(Boolean).join(', ');
  return probe.canPlayType(`${container}; codecs="${codecs}"`) !== '';
}

function supported() {
  const video = ['h264'];
  const mp4 = (codecs: string) => (window.MediaSource?.isTypeSupported(`video/mp4; codecs="${codecs}"`) ?? false) || probe.canPlayType(`video/mp4; codecs="${codecs}"`) === 'probably';
  if (mp4('hvc1.1.6.L120.B0')) video.push('hevc');
  if (mp4('av01.0.08M.08')) video.push('av1');
  if (mp4('vp09.00.51.08')) video.push('vp9');
  const audio = ['aac', ...['ac3', 'eac3', 'opus', 'flac'].filter((codec) => mp4(AUDIO[codec]!))];
  return { video: video.join(','), audio: audio.join(',') };
}

export function streamAddress(item: Item, options: { session: string; mediaIndex: number; quality: Quality; subtitle?: Stream; offset: number }) {
  const codecs = supported();
  const profile = `add-transcode-target(type=videoProfile&context=streaming&protocol=hls&container=mp4&videoCodec=${codecs.video}&audioCodec=${codecs.audio}&replace=true)`;
  return withToken('/video/:/transcode/universal/start.m3u8', {
    path: item.key,
    mediaIndex: options.mediaIndex,
    partIndex: 0,
    protocol: 'hls',
    fastSeek: 1,
    directPlay: 0,
    directStream: 1,
    directStreamAudio: 1,
    subtitles: isPicture(options.subtitle) ? 'burn' : 'none',
    subtitleSize: 100,
    audioBoost: 100,
    location: 'lan',
    offset: Math.floor(options.offset),
    maxVideoBitrate: options.quality?.kbps,
    videoResolution: options.quality?.resolution,
    videoQuality: options.quality ? 90 : 100,
    session: options.session,
    transcodeSessionId: options.session,
    'X-Plex-Session-Identifier': options.session,
    'X-Plex-Product': 'SymPlex Web',
    'X-Plex-Platform': 'Chrome',
    'X-Plex-Client-Profile-Name': 'generic',
    'X-Plex-Client-Profile-Extra': profile,
  });
}
