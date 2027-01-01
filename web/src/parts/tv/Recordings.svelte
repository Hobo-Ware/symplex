<script lang="ts">
  import { get, send } from '../../lib/api';
  import { bytes } from '../../lib/format';
  import { report, toast } from '../../lib/toast.svelte';
  import { cancel, dayOf, type Grab, loadPlans, nameOf, partOf, picked, plans, type Rule, showingOf, timeOf } from '../../lib/tv.svelte';
  import { href } from '../../lib/router.svelte';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Icon from '../Icon.svelte';
  import Notice from '../Notice.svelte';
  import Picture from '../Picture.svelte';
  import SettingRow from '../SettingRow.svelte';

  const KINDS: Record<number, string> = { 1: 'Film', 2: 'Every episode', 3: 'One season', 4: 'One episode' };
  const USED = ['onlyNewAirings', 'startOffsetMinutes', 'endOffsetMinutes', 'recordPartials', 'minVideoQuality'];

  let rules = $state<Rule[] | null>(null);
  let failure = $state('');
  let editing = $state<Rule | null>(null);

  async function load() {
    try {
      await loadPlans();
      rules = ((await get('/media/subscriptions', { includeGrabs: 1 })).MediaSubscription as Rule[] | undefined) ?? [];
      failure = '';
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  $effect(() => {
    void load();
    const timer = setInterval(() => !document.hidden && load(), 5000);
    return () => clearInterval(timer);
  });

  const running = $derived(plans.list.filter((g) => g.status === 'inprogress'));
  const coming = $derived(plans.list.filter((g) => g.status === 'scheduled' || g.status === 'inactive').toSorted((a, b) => showingOf(a.Metadata).beginsAt - showingOf(b.Metadata).beginsAt));
  const days = $derived([...Map.groupBy(coming, (g) => dayOf(showingOf(g.Metadata).beginsAt))]);
  const failed = $derived((rules ?? []).flatMap((r) => r.MediaGrabOperation ?? []).filter((g) => g.status === 'error' || (g.status === 'complete' && g.message)));

  const titleOf = (rule: Rule) => (rule.type !== 2 && rule.MediaGrabOperation?.[0] ? nameOf(rule.MediaGrabOperation[0].Metadata) : rule.title);

  async function drop(grab: Grab) {
    try {
      await cancel(grab);
      toast(grab.status === 'inprogress' ? 'Recording stopped' : `${nameOf(grab.Metadata)} will not be recorded`);
      await load();
    } catch (error) {
      report(error);
    }
  }

  async function save(id: string, value: string) {
    const setting = editing?.Setting?.find((s) => s.id === id);
    if (!editing || !setting) return;
    const old = setting.value;
    setting.value = value;
    try {
      await send('PUT', `/media/subscriptions/${editing.key}`, { [`prefs[${id}]`]: value });
    } catch (error) {
      setting.value = old;
      report(error);
    }
  }

  async function remove(rule: Rule) {
    try {
      await send('DELETE', `/media/subscriptions/${rule.key}`);
      toast(`${titleOf(rule)} is no longer recorded. Finished recordings stay in your library.`);
      editing = null;
      await load();
    } catch (error) {
      report(error);
    }
  }
</script>

{#snippet line(grab: Grab)}
  {const p = $derived(grab.Metadata)}
  {const s = $derived(showingOf(p))}
  <div class="line">
    <button class="open" onclick={() => (picked.programme = p)} aria-label={`About ${nameOf(p)}`}>
      <span class="still"><Picture url={p.thumb} width={112} height={63} icon="tv" /></span>
      <span class="text">
        <b class="clip">{nameOf(p)}</b>
        <span class="clip numbers">{[partOf(p), s.channelCallSign].filter(Boolean).join(' · ')}</span>
        {#if grab.message}<span class="why"><Icon name="triangle-alert" size={14} /> {grab.message}</span>{/if}
        {#if grab.status === 'inprogress'}<i class="bar"><i style:width="{grab.percent}%"></i></i>{/if}
      </span>
      <span class="when numbers">{timeOf(s.beginsAt)} to {timeOf(s.endsAt)}{#if grab.currentSize}<br />{bytes(grab.currentSize)}{/if}</span>
    </button>
    {#if grab.status !== 'error' && grab.status !== 'complete'}<Button icon="x" label={grab.status === 'inprogress' ? `Stop recording ${nameOf(p)}` : `Do not record ${nameOf(p)}`} text={false} tone="bare" onclick={() => drop(grab)} />{/if}
  </div>
{/snippet}

<div class="page">
  {#if failure && !rules}
    <Notice icon="wifi-off" title="Recordings did not load" text={failure} action="Try again" run={load} />
  {:else if !rules}
    {#each { length: 4 } as _}<div class="bone"></div>{/each}
  {:else if !rules.length && !plans.list.length}
    <Notice icon="circle" title="Nothing to record yet" text="Pick a programme in the guide and choose Record. Finished recordings appear in your library." action="Open the guide" href={href('/live/guide')} />
  {:else}
    {#if running.length}<section><h2><i class="dot"></i>Recording now</h2>{#each running as grab (grab.id)}{@render line(grab)}{/each}</section>{/if}
    {#each days as [day, list] (day)}<section><h2>{day}</h2>{#each list as grab (grab.id)}{@render line(grab)}{/each}</section>{/each}
    {#if failed.length}<section><h2>Went wrong</h2>{#each failed as grab (grab.id)}{@render line(grab)}{/each}</section>{/if}
    <section>
      <h2>Rules</h2>
      {#each rules as rule (rule.key)}
        <button class="rule" onclick={() => (editing = rule)}>
          <span class="text"><b class="clip">{titleOf(rule)}</b><span class="clip">{[KINDS[rule.type], rule.type === 2 && rule.airingsType.startsWith('New Airings') ? 'new only' : '', `to ${rule.librarySectionTitle}`].filter(Boolean).join(', ')}</span></span>
          <Icon name="chevron-right" />
        </button>
      {:else}<p class="none">No rules left. Finished one-off recordings clear themselves.</p>{/each}
    </section>
  {/if}
</div>

{#if editing}
  <Dialog title={titleOf(editing)} close={() => (editing = null)}>
    <p class="none">{KINDS[editing.type]}, saved to {editing.librarySectionTitle}</p>
    {#each (editing.Setting ?? []).filter((s) => USED.includes(s.id) && (editing!.type === 2 || s.id !== 'onlyNewAirings')) as setting (setting.id)}<SettingRow {setting} {save} />{/each}
    {#snippet footer()}<Button icon="trash-2" label="Remove this rule" tone="danger" onclick={() => remove(editing!)} /><Button label="Done" onclick={() => { editing = null; void load(); }} />{/snippet}
  </Dialog>
{/if}

<style>
  .page {
    max-width: 60rem;
    padding: 0.25rem var(--gutter);
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2rem;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    margin-bottom: 0.625rem;
    font-size: var(--text-l);
  }

  .dot {
    width: 0.625rem;
    height: 0.625rem;
    border-radius: 50%;
    background: var(--danger);
  }

  .line {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  .open,
  .rule {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 1rem;
    min-width: 0;
    min-height: 4.75rem;
    padding: 0.375rem 0.75rem;
    margin-left: -0.75rem;
    border-radius: var(--round-m);
    text-align: left;
  }

  .rule {
    width: calc(100% + 1.5rem);
    min-height: 3.75rem;
  }

  .rule :global(svg) {
    color: var(--faint);
  }

  .open:hover,
  .rule:hover {
    background: var(--wash);
  }

  .still {
    position: relative;
    flex: none;
    width: 7rem;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-s);
  }

  .text {
    flex: 1;
    display: grid;
    min-width: 0;
  }

  b {
    font-weight: 560;
  }

  .text span,
  .when,
  .none {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .why {
    color: var(--text);
  }

  .why :global(svg) {
    vertical-align: -0.125rem;
    color: var(--gold);
  }

  .when {
    flex: none;
    text-align: right;
  }

  .bar {
    height: 3px;
    margin-top: 0.375rem;
    border-radius: 3px;
    background: var(--wash-strong);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--danger);
  }

  .bone {
    height: 4.75rem;
    border-radius: var(--round-m);
    background: var(--wash);
  }

  @media (max-width: 560px) {
    .open {
      flex-wrap: wrap;
      gap: 0.25rem 0.875rem;
    }

    .still {
      width: 5rem;
    }

    .when {
      width: 100%;
      padding-left: 5.875rem;
      text-align: left;
    }

    .when br {
      display: none;
    }
  }
</style>
