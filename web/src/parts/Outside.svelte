<script lang="ts">
  import { untrack } from 'svelte';
  import { get } from '../lib/api';
  import { toast } from '../lib/toast.svelte';
  import type { Setting } from '../lib/types';
  import Button from './Button.svelte';
  import SettingRow from './SettingRow.svelte';

  let { settings, save }: { settings: Setting[]; save: (id: string, value: string) => Promise<void> } = $props();

  type Status = { state: 'off' | 'connecting' | 'ready' | 'problem'; problem: string | null; address: string | null };

  const IDS = ['SymPlexRelayEnabled', 'SymPlexRelayAddress', 'SymPlexRelayInvite'];
  const WORDS = { off: 'Off', connecting: 'Connecting…', ready: 'Ready', problem: 'Not working' };

  const rows = $derived(IDS.map((id) => settings.find((s) => s.id === id)).filter((s) => s !== undefined));
  let status = $state<Status | null>(null);
  let shown = $state<HTMLInputElement>();

  async function load() {
    try {
      status = (await get('/symplex/relay')) as unknown as Status;
    } catch {
      status = null;
    }
  }

  async function saveAndLook(id: string, value: string) {
    await save(id, value);
    await load();
  }

  $effect(() => {
    untrack(() => void load());
    const timer = setInterval(() => void load(), 2000);
    return () => clearInterval(timer);
  });

  async function copy() {
    shown?.select();
    const copied = await navigator.clipboard?.writeText(status?.address ?? '').then(
      () => true,
      () => false,
    );
    if (copied || document.execCommand('copy')) toast('Address copied');
  }
</script>

<section>
  <h3>Watch from outside</h3>
  {#each rows as setting (setting.id)}<SettingRow {setting} save={saveAndLook} />{/each}
  {#if status}
    <div class="state">
      <p role="status"><span class={['dot', status.state]}></span>{WORDS[status.state]}</p>
      {#if status.problem}<p class={{ why: true, bad: status.state === 'problem' }}>{status.problem}</p>{/if}
      {#if status.address}
        <div class="address">
          <input bind:this={shown} readonly value={status.address} aria-label="Address from outside" onfocus={(event) => event.currentTarget.select()} />
          <Button icon="copy" label="Copy address" text={false} tone="bare" onclick={copy} />
        </div>
        {#if status.state === 'ready'}<p class="why">Use this whole address, with https, in a browser or in the apps.</p>{/if}
      {/if}
    </div>
  {/if}
</section>

<style>
  section {
    margin-bottom: 2.5rem;
  }

  h3 {
    margin-bottom: 0.25rem;
    font-size: var(--text-l);
  }

  .state {
    display: grid;
    gap: 0.5rem;
    padding: 0.875rem 0;
    border-top: 1px solid var(--line);
  }

  p {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 540;
    overflow-wrap: anywhere;
  }

  .why {
    font-weight: 400;
    font-size: var(--text-s);
    color: var(--faint);
  }

  .bad {
    color: var(--danger);
  }

  .dot {
    flex: none;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: var(--line-strong);
  }

  .connecting {
    background: var(--soft);
  }

  .ready {
    background: var(--accent);
  }

  .problem {
    background: var(--danger);
  }

  .address {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }

  input {
    flex: 1;
    min-width: 0;
    height: var(--control);
    padding: 0 0.875rem;
    border: 0;
    border-radius: var(--round-m);
    outline: 0;
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
    text-overflow: ellipsis;
  }

  input:focus {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }
</style>
