import type { Item, Media, Stream } from '@web/lib/types';
import { Platform } from 'react-native';
import { link } from '../lib/server';
import type * as Device from '../tv/device';
import { isPicture, type Maker, piecesFor } from './plays';

const web = Platform.OS === 'web' ? (require('../tv/device') as typeof Device) : null;

export const maker: Maker = web ? web.device.kind : Platform.OS === 'ios' ? 'apple' : 'android';
export const panel = () => web?.panel();

export type Quality = { label: string; note: string; kbps: number; resolution: string };

export const QUALITIES: Quality[] = [
  { label: '4K', note: '40 Mbps', kbps: 40000, resolution: '3840x2160' },
  { label: '1080p, high', note: '20 Mbps', kbps: 20000, resolution: '1920x1080' },
  { label: '1080p', note: '8 Mbps', kbps: 8000, resolution: '1920x1080' },
  { label: '720p', note: '4 Mbps', kbps: 4000, resolution: '1280x720' },
  { label: '480p', note: '1.5 Mbps', kbps: 1500, resolution: '854x480' },
  { label: '240p', note: '0.3 Mbps', kbps: 320, resolution: '426x240' },
];

export const fileAddress = (media: Media) => link(media.Part[0]!.key);

export function streamAddress(item: Item, options: { session: string; media: number; quality?: Quality; subtitle?: Stream; offset: number }) {
  const picture = item.Media?.[options.media]?.Part[0]?.Stream?.find((stream) => stream.streamType === 1)?.codec;
  const pieces = piecesFor(maker, picture, panel());
  return link('/video/:/transcode/universal/start.m3u8', {
    path: item.key,
    mediaIndex: options.media,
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
    'X-Plex-Client-Profile-Name': 'generic',
    'X-Plex-Client-Profile-Extra': `add-transcode-target(type=videoProfile&context=streaming&protocol=hls&container=${pieces.container}&videoCodec=${pieces.video}&audioCodec=${pieces.audio}&replace=true)`,
  });
}

export const stopAddress = (session: string) => link('/video/:/transcode/universal/stop', { session });
