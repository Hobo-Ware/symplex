<script lang="ts">
  import { untrack } from 'svelte';
  import { get, send } from '../lib/api';
  import { ago } from '../lib/format';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import { report, toast } from '../lib/toast.svelte';
  import Button from './Button.svelte';

  type Status = { configured: boolean; connected: boolean; name?: string; syncedAt?: number; waiting: number; problem?: string; code?: string; url?: string };

  let status = $state<Status | null>(null);
  let busy = $state(false);

  const read = (answer: unknown) => (status = answer as Status);

  async function load() {
    try {
      const had = status?.connected;
      read(await get('/symplex/trakt'));
      if (had === false && status?.connected) toast(`Connected to Trakt as ${status.name}`);
    } catch {
      status = null;
    }
  }

  $effect(() => {
    untrack(() => void load());
    const timer = setInterval(() => (status?.code || (status?.connected && !status.syncedAt)) && load(), 2000);
    return () => clearInterval(timer);
  });

  async function act(method: 'POST' | 'DELETE', path: string) {
    busy = true;
    try {
      read(await send(method, path));
    } catch (error) {
      report(error);
      await load();
    } finally {
      busy = false;
    }
  }

  async function copy() {
    await navigator.clipboard.writeText(status?.code ?? '').then(
      () => toast('Code copied'),
      () => {},
    );
  }
</script>

{#if status}
  <div class="trakt">
    <div class="words">
      <b>Trakt</b>
      {#if status.connected}
        <p>Signed in as {status.name}. {status.syncedAt ? `Synced ${ago(status.syncedAt)}.` : 'Comparing your history now.'}{status.waiting ? ` ${status.waiting} still to send.` : ''}</p>
      {:else if status.code}
        <p>Open <a href={status.url} target="_blank" rel="noreferrer">{status.url?.replace('https://', '')}</a> and type this code.</p>
      {:else if status.configured}
        <p>Keeps your watched titles and ratings the same here and on Trakt.</p>
      {:else if session.me?.admin}
        <p>Add a Trakt client ID under <a href={href('/settings/services')}>Services</a> to connect.</p>
      {:else}
        <p>The owner of this server has not set up Trakt.</p>
      {/if}
      {#if status.problem}<p class="bad" role="alert">{status.problem}</p>{/if}
    </div>
    <div class="actions">
      {#if status.connected}
        <Button icon="refresh-cw" label="Sync now" {busy} onclick={() => act('POST', '/symplex/trakt/sync')} />
        <Button icon="unlink" label="Disconnect Trakt" text={false} tone="bare" onclick={() => act('DELETE', '/symplex/trakt')} />
      {:else if status.code}
        <button class="code numbers" onclick={copy} title="Copy this code" aria-label={`Copy code ${status.code}`}>{status.code}</button>
      {:else if status.configured}
        <Button icon="link" label="Connect" tone="main" {busy} onclick={() => act('POST', '/symplex/trakt/connect')} />
      {/if}
    </div>
  </div>
{/if}

<style>
  .trakt {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1.25rem;
    min-height: 5rem;
    padding: 0.875rem 0;
    border-block: 1px solid var(--line);
  }

  .words {
    flex: 1 1 18rem;
  }

  b {
    font-weight: 560;
  }

  p {
    font-size: var(--text-s);
    color: var(--faint);
  }

  a {
    color: var(--accent);
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }

  .bad {
    color: var(--danger);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }

  .code {
    padding: 0.375rem 0.875rem;
    border-radius: var(--round-m);
    background: var(--wash);
    font: 640 var(--text-xl) var(--font-title);
    letter-spacing: 0.12em;
  }

  .code:hover {
    background: var(--wash-strong);
  }
</style>
