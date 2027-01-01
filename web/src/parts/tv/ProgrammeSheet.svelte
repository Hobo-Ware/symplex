<script lang="ts">
  import { ApiError } from '../../lib/api';
  import { go } from '../../lib/router.svelte';
  import { session } from '../../lib/session.svelte';
  import { report, toast } from '../../lib/toast.svelte';
  import { cancel, dayOf, isOn, loadPlans, nameOf, type Offer, offersFor, partOf, planFor, type Programme, record, seconds, share, showingOf, timeOf } from '../../lib/tv.svelte';
  import { runtime } from '../../lib/format';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Icon from '../Icon.svelte';
  import Picture from '../Picture.svelte';
  import ChannelLogo from './ChannelLogo.svelte';

  let { programme, watching = false, close }: { programme: Programme; watching?: boolean; close: () => void } = $props();

  const LABELS: Record<number, string> = { 1: 'Record film', 2: 'Record series', 4: 'Record' };

  const showing = $derived(showingOf(programme));
  const now = seconds();
  const on = $derived(isOn(programme, now));
  const over = $derived(showing.endsAt <= now);
  const plan = $derived(planFor(programme));
  let offers = $state<Offer[] | null>(null);
  let busy = $state(0);

  $effect(() => {
    if (!session.me?.admin || over) return;
    offersFor(programme).then(
      (found) => (offers = found),
      () => (offers = []),
    );
    void loadPlans().catch(() => {});
  });

  async function start(offer: Offer) {
    busy = offer.type;
    try {
      await record(offer);
      toast(offer.type === 2 ? `Recording every episode of ${nameOf(programme)}` : on ? `Recording ${nameOf(programme)} now` : `${nameOf(programme)} will be recorded`);
    } catch (error) {
      if (error instanceof ApiError && error.status === 409) toast('This is already being recorded');
      else report(error);
    } finally {
      busy = 0;
    }
  }

  async function stop() {
    if (!plan) return;
    const running = plan.status === 'inprogress';
    busy = -1;
    try {
      await cancel(plan);
      toast(running ? 'Recording stopped' : `${nameOf(programme)} will not be recorded`);
    } catch (error) {
      report(error);
    } finally {
      busy = 0;
    }
  }
</script>

<Dialog title={nameOf(programme)} {close}>
  <div class="sheet">
    {#if programme.thumb}<div class="still"><Picture url={programme.thumb} width={544} height={306} eager /></div>{/if}
    <div class="where">
      <ChannelLogo url={showing.channelThumb} name={showing.channelCallSign ?? ''} />
      <div>
        <b class="clip">{showing.channelCallSign}</b>
        <span class="numbers">{dayOf(showing.beginsAt)}, {timeOf(showing.beginsAt)} to {timeOf(showing.endsAt)} · {runtime((showing.endsAt - showing.beginsAt) * 1000)}</span>
      </div>
    </div>
    {#if on}<div class="bar" role="img" aria-label={`${Math.round(share(programme, now) * 100)} percent done`}><i style:width="{share(programme, now) * 100}%"></i></div>{/if}
    {#if partOf(programme)}<p class="part numbers">{partOf(programme)}</p>{/if}
    {#if programme.summary}<p class="summary">{programme.summary}</p>{/if}
    {#if programme.Genre?.length || programme.contentRating}<p class="facts">{[programme.contentRating, ...(programme.Genre ?? []).map((g) => g.tag)].filter(Boolean).join(', ')}</p>{/if}
    {#if plan}<p class="plan"><i></i>{plan.status === 'inprogress' ? 'Being recorded now' : 'Will be recorded'}</p>{/if}
    {#if offers?.length === 0 && !over}<p class="facts"><Icon name="info" size={16} /> To record this, first add a library for {programme.type === 'movie' ? 'films' : 'shows'} in Settings.</p>{/if}
  </div>
  {#snippet footer()}
    {#if session.me?.admin && !over}
      {#if plan}
        <Button icon="x" label={plan.status === 'inprogress' ? 'Stop recording' : 'Do not record'} tone="danger" busy={busy === -1} onclick={stop} />
      {/if}
      {#each (offers ?? []).filter((o) => !plan || o.type === 2) as offer (offer.type)}
        <Button icon={offer.type === 2 ? 'layers' : 'circle'} label={LABELS[offer.type] ?? offer.title} busy={busy === offer.type} onclick={() => start(offer)} />
      {/each}
    {/if}
    {#if on && !watching}<Button icon="play" fill label="Watch" tone="main" onclick={() => { close(); go(`/watch/live/${encodeURIComponent(showing.channelIdentifier)}`); }} />{:else if over || !session.me?.admin}<Button label="Close" onclick={close} />{/if}
  {/snippet}
</Dialog>

<style>
  .sheet {
    display: grid;
    gap: 0.875rem;
  }

  .still {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-m);
    overflow: hidden;
  }

  .where {
    display: flex;
    align-items: center;
    gap: 0.875rem;
  }

  .where div {
    display: grid;
    min-width: 0;
  }

  .where span,
  .facts {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .facts :global(svg) {
    vertical-align: -0.1875rem;
  }

  .part {
    font-weight: 560;
  }

  .summary {
    color: var(--soft);
  }

  .bar {
    height: 3px;
    border-radius: 3px;
    background: var(--wash-strong);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .plan {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 540;
  }

  .plan i {
    width: 0.625rem;
    height: 0.625rem;
    border-radius: 50%;
    background: var(--danger);
  }
</style>
