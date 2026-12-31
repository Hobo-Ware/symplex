<script lang="ts">
  import { announce } from '../../lib/actions.svelte';
  import { get, item as loadItem, send, withToken, type Params } from '../../lib/api';
  import { picture } from '../../lib/look.svelte';
  import { toast } from '../../lib/toast.svelte';
  import type { Item, Tag } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Field from '../Field.svelte';
  import Icon from '../Icon.svelte';

  type Choice = { key: string; ratingKey: string; thumb: string; selected?: boolean; provider?: string };
  type Values = Record<string, { value: string; locked: boolean }>;

  let { item, close }: { item: Item; close: () => void } = $props();

  const TYPE = { movie: 1, show: 2, season: 3, episode: 4, artist: 8, album: 9, track: 10, clip: 12, photo: 13, playlist: 15, collection: 18 } as const;
  const TEXTS: [keyof Item, string, 'text' | 'long' | 'date' | 'number', string[]][] = [
    ['title', 'Title', 'text', []],
    ['titleSort', 'Sort title', 'text', ['playlist', 'photo']],
    ['originalTitle', 'Original title', 'text', ['playlist', 'collection', 'photo', 'season', 'album', 'artist']],
    ['tagline', 'Tagline', 'text', ['playlist', 'collection', 'photo', 'season', 'episode', 'album', 'artist', 'track']],
    ['originallyAvailableAt', 'Release date', 'date', ['playlist', 'collection', 'photo', 'season', 'artist', 'track']],
    ['contentRating', 'Content rating', 'text', ['playlist', 'photo', 'season', 'artist', 'album', 'track']],
    ['studio', 'Studio', 'text', ['playlist', 'collection', 'photo', 'season', 'episode', 'artist', 'track']],
    ['summary', 'Summary', 'long', ['track']],
  ];
  const TAGS: [string, keyof Item, string][] = [
    ['genre', 'Genre', 'Genres'],
    ['director', 'Director', 'Directors'],
    ['writer', 'Writer', 'Writers'],
    ['collection', 'Collection', 'Collections'],
    ['label', 'Label', 'Labels'],
  ];
  const ART: [string, string, string][] = [
    ['posters', 'Poster', 'thumb'],
    ['arts', 'Background', 'art'],
    ['clearLogos', 'Logo', 'clearLogo'],
  ];

  const isList = $derived(item.type === 'playlist');
  let tab = $state<'words' | 'tags' | 'pictures'>('words');
  let full = $state<Item | null>(null);
  let values = $state<Values>({});
  let tags = $state<Record<string, string[]>>({});
  let before: { values: Values; tags: Record<string, string[]> } = { values: {}, tags: {} };
  let artKind = $state('posters');
  let choices = $state<Choice[] | null>(null);
  let address = $state('');
  let failure = $state('');
  let busy = $state(false);



  $effect(() => {
    const load = isList ? get(`/playlists/${item.ratingKey}`).then((found) => found.Metadata?.[0] ?? item) : loadItem(item.ratingKey, { includeFields: 1 });
    load
      .then((found) => {
        const locked = new Set((found.Field ?? []).filter((f) => f.locked).map((f) => f.name));
        for (const [name, , , without] of TEXTS) if (!without.includes(found.type)) values[name] = { value: String(found[name] ?? ''), locked: locked.has(name) };
        for (const [key, field] of TAGS) tags[key] = ((found[field] as Tag[] | undefined) ?? []).map((t) => t.tag);
        before = JSON.parse(JSON.stringify({ values, tags }));
        full = found;
      })
      .catch((error) => (failure = error.message));
  });

  $effect(() => {
    if (tab !== 'pictures') return;
    const kind = artKind;
    choices = null;
    get(`/library/metadata/${item.ratingKey}/${kind}`)
      .then((found) => kind === artKind && (choices = (found.Metadata ?? []) as unknown as Choice[]))
      .catch((error) => (failure = error.message));
  });

  async function save() {
    busy = true;
    failure = '';
    const changed: Params = {};
    const patch: Record<string, unknown> = {};
    for (const [name, now] of Object.entries(values)) {
      const old = before.values[name]!;
      if (now.value !== old.value) changed[isList ? name : `${name}.value`] = now.value === '' ? ' ' : now.value;
      if (now.value !== old.value) patch[name] = now.value || undefined;
      if (!isList && now.locked !== old.locked) changed[`${name}.locked`] = now.locked ? '1' : '0';
    }
    for (const [key, list] of Object.entries(tags)) {
      const old = before.tags[key] ?? [];
      if (JSON.stringify(old) === JSON.stringify(list)) continue;
      list.forEach((tag, at) => (changed[`${key}[${at}].tag.tag`] = tag));
      const removed = old.filter((tag) => !list.includes(tag));
      if (removed.length) changed[`${key}[].tag.tag-`] = removed.map(encodeURIComponent).join(',');
      changed[`${key}.locked`] = '1';
    }
    try {
      if (Object.keys(changed).length) {
        if (isList) await send('PUT', `/playlists/${item.ratingKey}`, changed);
        else await send('PUT', `/library/sections/${full?.librarySectionID ?? item.librarySectionID}/all`, { type: TYPE[item.type], id: item.ratingKey, ...changed });
        announce({ ids: new Set([item.ratingKey]), patch: patch as Partial<Item> });
        toast(`Saved ${values.title?.value || item.title}`);
      }
      close();
    } catch (error) {
      failure = (error as Error).message;
    } finally {
      busy = false;
    }
  }

  async function usePicture(url: string) {
    try {
      await send(url.startsWith('http') ? 'POST' : 'PUT', `/library/metadata/${item.ratingKey}/${artKind}`, { url });
      await refreshPicture();
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  async function upload(event: Event) {
    const file = (event.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    try {
      await send('POST', `/library/metadata/${item.ratingKey}/${artKind}`, {}, file);
      await refreshPicture();
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  async function refreshPicture() {
    address = '';
    choices = ((await get(`/library/metadata/${item.ratingKey}/${artKind}`)).Metadata ?? []) as unknown as Choice[];
    const fresh = isList ? undefined : await loadItem(item.ratingKey);
    if (fresh) announce({ ids: new Set([item.ratingKey]), patch: { thumb: fresh.thumb, art: fresh.art, Image: fresh.Image, UltraBlurColors: fresh.UltraBlurColors } });
  }

  function addTag(key: string, event: KeyboardEvent) {
    const box = event.currentTarget as HTMLInputElement;
    const name = box.value.trim().replace(/,$/, '');
    if (!['Enter', ','].includes(event.key) || !name) return;
    event.preventDefault();
    if (!tags[key]!.includes(name)) tags[key] = [...tags[key]!, name];
    box.value = '';
  }
</script>

<Dialog title={`Edit ${item.title}`} {close} wide>
  {#if !isList}
    <div class="tabs" role="tablist">
      {#each [['words', 'Details'], ['tags', 'Tags'], ['pictures', 'Pictures']] as const as [key, label] (key)}
        <button role="tab" aria-selected={tab === key} class={{ on: tab === key }} onclick={() => (tab = key)}>{label}</button>
      {/each}
    </div>
  {/if}
  <div class="pane">
    {#if failure}<p class="bad" role="alert">{failure}</p>{/if}
    {#if !full}
      <div class="bone"></div>
    {:else if tab === 'words'}
      <div class="fields">
        {#each TEXTS as [name, label, kind] (name)}
          {#if values[name]}
            <div class={{ whole: kind === 'long' || name === 'title' }}>
              {#if isList}<Field {label} {kind} bind:value={values[name].value} />{:else}<Field {label} {kind} bind:value={values[name].value} bind:locked={values[name].locked} />{/if}
            </div>
          {/if}
        {/each}
      </div>
    {:else if tab === 'tags'}
      <div class="tags">
        {#each TAGS as [key, , label] (key)}
          <div>
            <span class="label" id={`tags-${key}`}>{label}</span>
            <div class="box">
              {#each tags[key] ?? [] as tag (tag)}<button title="Remove" onclick={() => (tags[key] = tags[key]!.filter((t) => t !== tag))}>{tag}<Icon name="x" size={13} /></button>{/each}
              <input placeholder="Add, then press Enter" aria-labelledby={`tags-${key}`} onkeydown={(event) => addTag(key, event)} />
            </div>
          </div>
        {/each}
      </div>
    {:else}
      <div class="tools">
        {#each ART as [key, label] (key)}<button class={{ on: artKind === key }} aria-pressed={artKind === key} onclick={() => (artKind = key)}>{label}</button>{/each}
        <span class="space"></span>
        <label class="upload"><Icon name="upload" size={16} />Upload<input class="away" type="file" accept="image/*" onchange={upload} /></label>
      </div>
      <form
        onsubmit={(event) => {
          event.preventDefault();
          if (address.trim()) void usePicture(address.trim());
        }}
      >
        <input type="url" placeholder="Or paste a picture address and press Enter" aria-label="Picture address" bind:value={address} />
      </form>
      <div class={['choices', artKind]}>
        {#each choices ?? [] as choice (choice.ratingKey)}
          <button class={{ on: choice.selected }} aria-pressed={!!choice.selected} aria-label={choice.selected ? 'In use' : 'Use this picture'} onclick={() => usePicture(choice.ratingKey)}>
            <img src={choice.thumb.startsWith('http') ? picture(choice.thumb, 240, 360) : withToken(choice.thumb)} alt="" loading="lazy" />
          </button>
        {:else}
          {#if choices}<p>No pictures yet. Upload one, or paste an address.</p>{/if}
        {/each}
      </div>
    {/if}
  </div>
  {#snippet footer()}
    <Button label="Cancel" onclick={close} />
    <Button icon="check" label="Save" tone="main" {busy} onclick={save} />
  {/snippet}
</Dialog>

<style>
  .tabs,
  .tools {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    margin: 0 0 1.25rem -0.5rem;
  }

  .tabs button,
  .tools button {
    height: 2.25rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    color: var(--soft);
    font-weight: 540;
  }

  .tabs button:hover,
  .tools button:hover {
    background: var(--wash);
  }

  .tabs .on,
  .tools .on {
    background: var(--wash-strong);
    color: var(--accent);
  }

  .pane {
    min-height: min(29rem, 56dvh);
  }

  .pane > .bone {
    height: 26rem;
  }

  .fields {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 1rem 1.25rem;
  }

  .whole {
    grid-column: 1 / -1;
  }

  .tags {
    display: grid;
    gap: 1.25rem;
  }

  .label {
    font-size: var(--text-s);
    font-weight: 560;
    color: var(--soft);
  }

  .box {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
    margin-top: 0.375rem;
    padding: 0.4375rem;
    border-radius: var(--round-m);
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  .box:focus-within {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .box button {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    height: 1.875rem;
    padding: 0 0.625rem;
    border-radius: var(--round-s);
    background: var(--wash-strong);
    font-size: var(--text-s);
    font-weight: 520;
  }

  .box input {
    flex: 1;
    min-width: 11rem;
    height: 1.875rem;
    border: 0;
    outline: 0;
    padding: 0 0.5rem;
    background: none;
  }

  .space {
    flex: 1;
  }

  .upload {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.25rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    font-weight: 540;
    box-shadow: inset 0 0 0 1px var(--line-strong);
    cursor: pointer;
  }

  .upload:hover {
    background: var(--wash-strong);
  }

  form input {
    width: 100%;
    height: 2.75rem;
    padding: 0 1rem;
    border: 0;
    outline: 0;
    border-radius: 99rem;
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  form input:focus {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .choices {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(8rem, 100%), 1fr));
    gap: 0.875rem;
    margin-top: 1.25rem;
  }

  .arts {
    grid-template-columns: repeat(auto-fill, minmax(min(13rem, 100%), 1fr));
  }

  .choices button {
    border-radius: var(--round-m);
    overflow: hidden;
    background: var(--wash);
    outline: 2.5px solid transparent;
    outline-offset: 3px;
    transition: outline-color var(--quick);
  }

  .choices button:hover {
    outline-color: var(--line-strong);
  }

  .choices .on {
    outline-color: var(--accent);
  }

  .choices img {
    width: 100%;
    aspect-ratio: 2 / 3;
    object-fit: cover;
  }

  .arts img {
    aspect-ratio: 16 / 9;
  }

  .clearLogos img {
    aspect-ratio: 16 / 9;
    object-fit: contain;
    padding: 0.75rem;
    background: oklch(0.3 0.01 230);
  }

  .bad {
    margin-bottom: 1rem;
    color: var(--danger);
  }

  .choices p {
    grid-column: 1 / -1;
    color: var(--faint);
  }

  @media (max-width: 600px) {
    .fields {
      grid-template-columns: 1fr;
    }
  }
</style>
