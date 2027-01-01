<script lang="ts">
  import { runtime } from '../../lib/format';
  import { href } from '../../lib/router.svelte';
  import { byChannel, type Channel, HOUR, isOn, loadGrid, nameOf, partOf, picked, planFor, type Programme, seconds, share, showingOf, timeOf } from '../../lib/tv.svelte';
  import Button from '../Button.svelte';
  import Picture from '../Picture.svelte';
  import ChannelLogo from './ChannelLogo.svelte';

  let { channels }: { channels: Channel[] | null } = $props();

  let list = $state.raw<Programme[] | null>(null);
  let now = $state(seconds());

  const rows = $derived(byChannel(list ?? []));
  const cards = $derived(
    (channels ?? []).map((channel) => {
      const row = rows.get(channel.id) ?? [];
      return { channel, on: row.find((p) => isOn(p, now)), next: row.find((p) => showingOf(p).beginsAt > now) };
    }),
  );

  async function load() {
    now = seconds();
    list = await loadGrid(now, now + 3 * HOUR).catch(() => list ?? []);
  }

  $effect(() => {
    void load();
    const clock = setInterval(() => (now = seconds()), 15_000);
    const fresh = setInterval(() => !document.hidden && load(), 10 * 60_000);
    return () => {
      clearInterval(clock);
      clearInterval(fresh);
    };
  });

  const left = (p: Programme) => `${runtime((showingOf(p).endsAt - now) * 1000)} left`;
</script>

<div class="cards">
  {#if !channels || !list}
    {#each { length: 12 } as _}<div class="card"><div class="still"></div><div class="words"><div class="bone"></div></div></div>{/each}
  {:else}
    {#each cards as { channel, on, next } (channel.id)}
      <article class="card">
        <a href={href(`/watch/live/${encodeURIComponent(channel.id)}`)} aria-label={`Watch ${on ? `${nameOf(on)} on ` : ''}${channel.title}`}>
          <div class="still">
            {#if on?.thumb}
              <Picture url={on.thumb} width={320} height={180} icon="tv" />
              <span class="logo"><ChannelLogo url={channel.thumb} name={channel.title} width={56} height={34} /></span>
            {:else}<span class="alone"><ChannelLogo url={channel.thumb} name={channel.title} width={96} height={60} /></span>{/if}
            {#if on}<i class="bar"><i style:width="{share(on, now) * 100}%"></i></i>{/if}
          </div>
        </a>
        <div class="words">
          <div class="text">
            <b class="clip">{#if on && planFor(on)}<i class="dot" title="Recording"></i>{/if}{on ? nameOf(on) : channel.title}</b>
            <span class="clip numbers">{on ? [left(on), partOf(on)].filter(Boolean).join(' · ') : 'No guide for this channel'}</span>
            <span class="clip numbers next">{next ? `${timeOf(showingOf(next).beginsAt)} ${nameOf(next)}` : '\u00a0'}</span>
          </div>
          {#if on}<Button icon="info" label={`About ${nameOf(on)}`} text={false} tone="bare" onclick={() => (picked.programme = on)} />{/if}
        </div>
      </article>
    {/each}
  {/if}
</div>

<style>
  .cards {
    container-type: inline-size;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 16.5rem), 1fr));
    gap: 1.75rem 1.25rem;
    padding: 0.5rem var(--gutter);
  }

  .card {
    min-width: 0;
  }

  .still {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-m);
    background: var(--wash);
    box-shadow: var(--shade);
    overflow: hidden;
    transition: scale var(--calm) var(--ease);
  }

  a:hover .still {
    scale: 1.02;
  }

  .alone {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
  }

  .logo {
    position: absolute;
    left: 0.625rem;
    bottom: 0.75rem;
    border-radius: var(--round-s);
    box-shadow: var(--shade);
  }

  .bar {
    position: absolute;
    inset: auto 0 0;
    height: 3px;
    background: oklch(0 0 0 / 0.5);
  }

  .bar i {
    display: block;
    height: 100%;
    background: oklch(0.87 0.105 178);
  }

  .words {
    display: flex;
    align-items: start;
    gap: 0.25rem;
    margin: 0.625rem -0.5rem 0 0.125rem;
  }

  .text {
    flex: 1;
    display: grid;
    min-width: 0;
    height: 4.125rem;
    align-content: start;
  }

  b {
    font-weight: 560;
  }

  .text span {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .text .next {
    color: var(--faint);
  }

  .dot {
    display: inline-block;
    width: 0.5625rem;
    height: 0.5625rem;
    margin-right: 0.4375rem;
    border-radius: 50%;
    background: var(--danger);
  }

  .bone {
    width: 60%;
    height: 1rem;
    margin-bottom: 3.125rem;
    border-radius: var(--round-s);
    background: var(--wash);
  }

  @media (max-width: 560px) {
    .cards {
      gap: 0.25rem;
    }

    .card {
      display: grid;
      grid-template-columns: 8.75rem minmax(0, 1fr);
      gap: 0.875rem;
      align-items: center;
      min-height: 5.5rem;
    }

    .words {
      margin-top: 0;
    }

    .text {
      height: auto;
    }

    .logo {
      left: 0.375rem;
      bottom: 0.5rem;
      transform: scale(0.8);
      transform-origin: left bottom;
    }

    .bone {
      margin: 0;
    }
  }

  @container (max-width: 15rem) {
    .card {
      grid-template-columns: minmax(0, 1fr);
      gap: 0.5rem;
      margin-bottom: 1rem;
    }
  }
</style>
