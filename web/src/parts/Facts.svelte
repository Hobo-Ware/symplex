<script lang="ts">
  import { bitrate, bytes, channels, count, endsAt, resolution, runtime, shortDate } from '../lib/format';
  import type { Item, Media } from '../lib/types';
  import Icon from './Icon.svelte';

  let { item, media }: { item: Item; media?: Media } = $props();

  const NAMES: Record<string, string> = { imdb: 'IMDb', rottentomatoes: 'RT', themoviedb: 'TMDB', thetvdb: 'TVDB', trakt: 'Trakt', tvmaze: 'TVmaze' };

  const video = $derived(media?.Part[0]?.Stream?.find((s) => s.streamType === 1));
  const range = $derived(video?.DOVIPresent ? 'Dolby Vision' : video?.colorTrc === 'smpte2084' ? 'HDR10' : video?.colorTrc === 'arib-std-b67' ? 'HLG' : '');
  const badges = $derived([resolution(media), range, channels(media?.audioChannels)].filter(Boolean));
  const plain = $derived(
    [
      item.type === 'episode' ? shortDate(item.originallyAvailableAt) : item.year,
      item.contentRating,
      item.type === 'show' ? count(item.childCount, 'season') : runtime(item.duration),
      item.type === 'show' ? count(item.leafCount, 'episode') : '',
    ].filter(Boolean) as string[],
  );
  const scores = $derived.by(() => {
    const list = item.Rating?.length
      ? item.Rating
      : [
          ...(item.rating ? [{ image: item.ratingImage ?? '', value: item.rating, type: 'critic' as const }] : []),
          ...(item.audienceRating ? [{ image: item.audienceRatingImage ?? '', value: item.audienceRating, type: 'audience' as const }] : []),
        ];
    return list.map((rating) => {
      const source = rating.image.split('://')[0] ?? '';
      const percent = source === 'rottentomatoes';
      return {
        name: `${NAMES[source] ?? 'Score'}${percent ? (rating.type === 'critic' ? ' critics' : ' audience') : ''}`,
        value: percent ? `${Math.round(rating.value * 10)}%` : rating.value.toFixed(1),
      };
    });
  });
</script>

<div class="facts numbers">
  <p>
    {#each plain as fact}<span>{fact}</span>{/each}
    {#if badges.length}<span class="badges">{#each badges as badge}<span class="badge" title={media ? [media.videoCodec?.toUpperCase(), bitrate(media.bitrate), bytes(media.Part.reduce((sum, p) => sum + (p.size ?? 0), 0))].filter(Boolean).join(' · ') : undefined}>{badge}</span>{/each}</span>{/if}
    {#if item.duration && item.type !== 'show'}<span class="end"><Icon name="clock" size={14} />Ends {endsAt(item.duration - (item.viewOffset ?? 0))}</span>{/if}
  </p>
  {#if scores.length}
    <dl>
      {#each scores as score}<div title={score.name.replace('RT', 'Rotten Tomatoes')}><dd>{score.value}</dd><dt>{score.name}</dt></div>{/each}
    </dl>
  {/if}
</div>

<style>
  p {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem 1rem;
    min-height: 1.75rem;
    font-weight: 540;
    color: var(--soft);
  }

  .badge {
    padding: 0.0625rem 0.5rem;
    border-radius: var(--round-s);
    font-size: var(--text-s);
    background: var(--wash-strong);
  }

  .badges {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }

  .end {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    color: var(--faint);
    font-weight: 440;
  }

  dl {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem 1.75rem;
    margin-top: 0.875rem;
  }

  dd {
    font: 660 1.25rem/1.1 var(--font-title);
  }

  dt {
    font-size: var(--text-xs);
    color: var(--faint);
  }
</style>
