<script lang="ts">
  import { item as loadItem, withToken } from '../../lib/api';
  import { bitrate, bytes, channels, resolution, runtime } from '../../lib/format';
  import type { Item, Stream } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Notice from '../Notice.svelte';

  let { item, close }: { item: Item; close: () => void } = $props();

  let full = $state<Item | null>(null);
  let failure = $state('');

  function load() {
    failure = '';
    loadItem(item.ratingKey, { checkFiles: 1 })
      .then((found) => (full = found))
      .catch((error) => (failure = error.message));
  }

  load();

  const KINDS = { 1: 'Video', 2: 'Audio', 3: 'Subtitles', 4: 'Lyrics' } as const;
  const factsOf = (s: Stream) =>
    s.streamType === 1
      ? [s.width && `${s.width} × ${s.height}`, s.frameRate && `${s.frameRate} fps`, s.bitDepth && `${s.bitDepth} bit`, s.profile, bitrate(s.bitrate)]
      : s.streamType === 2
        ? [channels(s.channels), s.samplingRate && `${s.samplingRate / 1000} kHz`, bitrate(s.bitrate), s.title]
        : [s.title, s.forced && 'Forced', s.key && 'Separate file'];
</script>

<Dialog title="File details" {close} wide>
  {#if failure}<Notice icon="circle-alert" title="The file details did not load" text={failure} action="Try again" run={load} />{/if}
  {#each full?.Media ?? [] as media (media.id)}
    {#each media.Part as part (part.id)}
      <section>
        <p class="path">{part.file}</p>
        <div class="line numbers">
          <span>{[resolution(media), media.container?.toUpperCase(), bitrate(media.bitrate), bytes(part.size), runtime(part.duration)].filter(Boolean).join(' · ')}</span>
          <Button icon="download" label="Download" size="s" href={withToken(part.key, { download: 1 })} download />
        </div>
        <table>
          <thead class="away"><tr><th>Kind</th><th>Name</th><th>Details</th></tr></thead>
          <tbody>
            {#each part.Stream ?? [] as stream (stream.id)}
              <tr><td>{KINDS[stream.streamType]}</td><td>{stream.streamType === 2 ? stream.displayTitle : (stream.extendedDisplayTitle ?? stream.displayTitle)}</td><td class="numbers">{factsOf(stream).filter(Boolean).join(', ')}</td></tr>
            {/each}
          </tbody>
        </table>
      </section>
    {/each}
  {:else}
    {#if !failure}<p class="path">{item.title}</p><div class="bone" role="status"><span class="away">Loading</span></div>{/if}
  {/each}
</Dialog>

<style>
  section + section {
    margin-top: 2rem;
  }

  .path {
    overflow-wrap: anywhere;
    font-weight: 540;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    margin: 0.375rem 0 1rem;
    color: var(--soft);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-s);
  }

  td {
    padding: 0.625rem 1rem 0.625rem 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
  }

  td:first-child,
  td:last-child {
    color: var(--soft);
  }

  .bone {
    height: 14rem;
    margin-top: 1rem;
  }
</style>
