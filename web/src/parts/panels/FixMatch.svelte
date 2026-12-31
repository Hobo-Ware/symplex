<script lang="ts">
  import { announce } from '../../lib/actions.svelte';
  import { get, send } from '../../lib/api';
  import { toast } from '../../lib/toast.svelte';
  import type { Item } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Field from '../Field.svelte';
  import Picture from '../Picture.svelte';

  type Match = { guid: string; name: string; year?: number; score?: number; thumb?: string; summary?: string };

  let { item, close }: { item: Item; close: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let title = $state(item.title);
  // svelte-ignore state_referenced_locally
  let year = $state(item.year ? String(item.year) : '');
  let found = $state<Match[] | null>(null);
  let failure = $state('');
  let busy = $state(false);

  async function look(event?: SubmitEvent) {
    event?.preventDefault();
    found = null;
    failure = '';
    try {
      found = ((await get(`/library/metadata/${item.ratingKey}/matches`, { manual: 1, title, year })).SearchResult as Match[] | undefined) ?? [];
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  void look();

  async function use(match: Match) {
    busy = true;
    try {
      await send('PUT', `/library/metadata/${item.ratingKey}/match`, { guid: match.guid, name: match.name, year: match.year });
      toast(`Matched to ${match.name}. New details are on their way.`);
      announce({ ids: new Set([item.ratingKey]), patch: { title: match.name, year: match.year } });
      close();
    } catch (error) {
      failure = (error as Error).message;
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title="Fix the match" {close} wide>
  <form onsubmit={look}>
    <Field label="Title" bind:value={title} />
    <Field label="Year" bind:value={year} inputmode="numeric" maxlength={4} />
    <Button icon="search" label="Search" type="submit" tone="main" />
  </form>
  <div class="found">
    {#if failure}
      <p role="alert">{failure}</p>
    {:else if found === null}
      {#each { length: 3 } as _}<div class="bone"></div>{/each}
    {:else}
      {#each found as match (match.guid)}
        <button onclick={() => !busy && use(match)}>
          <span class="cover"><Picture url={match.thumb} width={60} height={90} /></span>
          <span class="words"><b class="clip">{match.name}</b><small class="numbers">{match.year ?? 'Year unknown'}</small>{#if match.summary}<span class="summary">{match.summary}</span>{/if}</span>
        </button>
      {:else}
        <p>Nothing found. Try the original title or leave the year empty, and check that the server can reach the internet.</p>
      {/each}
    {/if}
  </div>
</Dialog>

<style>
  form {
    display: grid;
    grid-template-columns: 1fr 6rem auto;
    align-items: end;
    gap: 0.75rem;
  }

  form :global(.button) {
    height: 2.75rem;
  }

  .found {
    display: grid;
    align-content: start;
    gap: 0.25rem;
    min-height: 20rem;
    margin: 1.25rem -0.625rem 0;
  }

  .found button {
    display: grid;
    grid-template-columns: 3.75rem 1fr;
    gap: 1rem;
    padding: 0.625rem;
    border-radius: var(--round-m);
    text-align: start;
  }

  .found button:hover {
    background: var(--wash);
  }

  .cover {
    position: relative;
    aspect-ratio: 2 / 3;
    border-radius: var(--round-s);
  }

  .words {
    display: grid;
    align-content: center;
    min-width: 0;
  }

  small,
  p {
    color: var(--faint);
  }

  p {
    padding: 0 0.625rem;
  }

  .summary {
    font-size: var(--text-s);
    color: var(--soft);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .bone {
    height: 6.5rem;
  }

  @media (max-width: 600px) {
    form {
      grid-template-columns: 1fr auto;
    }

    form > :global(:first-child) {
      grid-column: 1 / -1;
    }
  }
</style>
