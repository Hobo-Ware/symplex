<script lang="ts">
  import { send } from '../lib/api';
  import { session } from '../lib/session.svelte';
  import { toast } from '../lib/toast.svelte';
  import Button from './Button.svelte';
  import Field from './Field.svelte';
  import Icon from './Icon.svelte';

  const LENGTH = 5;

  type Television = { name: string; address: string };
  type Connected = Television & { code: string };

  let code = $state('');
  let found = $state<Television | null>(null);
  let done = $state<Connected | null>(null);
  let problem = $state('');
  let busy = $state(false);
  let connecting = $state(false);

  const plain = (written: string) => written.replace(/[^a-z0-9]/gi, '').toUpperCase();

  const reason = (error: unknown) => {
    const status = (error as { status?: number }).status;
    return status === 404 ? 'No TV is waiting with that code. Check the screen: a code lasts 10 minutes.' : status === 429 ? 'Too many wrong codes. Wait five minutes, then try again.' : (error as Error).message;
  };

  async function ask(step: 'look' | 'confirm', asked: string) {
    busy = true;
    connecting = step === 'confirm';
    problem = '';
    const stale = () => step === 'look' && plain(code) !== asked;
    try {
      const television = (await send('POST', `/symplex/pair/${step}`, {}, { code: asked })) as unknown as Television;
      if (stale()) return;
      if (step === 'look') {
        found = television;
        if (matchMedia('(pointer: coarse)').matches) (document.activeElement as HTMLElement | null)?.blur();
      } else {
        done = { ...television, code: asked };
        found = null;
        code = '';
      }
    } catch (error) {
      if (stale()) return;
      found = null;
      problem = reason(error);
    } finally {
      busy = false;
      connecting = false;
    }
  }

  async function undo(connected: Connected) {
    busy = true;
    problem = '';
    try {
      await send('POST', '/symplex/pair/undo', {}, { code: connected.code });
      toast(`Disconnected ${connected.name}`);
      done = null;
    } catch (error) {
      problem = (error as { status?: number }).status === 404 ? 'It is too late to undo this here.' : (error as Error).message;
    } finally {
      busy = false;
    }
  }

  function typed(written: string) {
    const before = plain(code);
    code = written;
    const now = plain(written);
    if (now === before) return;
    found = null;
    problem = '';
    if (now.length === LENGTH) void ask('look', now);
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    const now = plain(code);
    if (now.length !== LENGTH) return void (problem = `The code has ${LENGTH} letters and numbers.`);
    if (!busy && !found) void ask('look', now);
  }

  const focus = (node: HTMLElement) => node.querySelector('input')?.focus();
</script>

{#if done}
  <div class="done" role="status">
    <Icon name="circle-check" size={48} />
    <h3>{done.name} is connected</h3>
    <p>It opens your library by itself in a moment.</p>
    <div class="actions">
      <Button label="Connect another TV" onclick={() => { done = null; problem = ''; }} />
      <Button label="Undo" tone="bare" {busy} onclick={() => undo(done!)} />
    </div>
    <p class="bad" role="alert">{problem}</p>
  </div>
{:else}
  <form onsubmit={submit}>
    <p class="soft">Open SymPlex on your TV and type the code it shows.</p>
    <div class="code" {@attach focus}>
      <Field label="Code from the TV" bind:value={() => code, typed} autocomplete="off" autocapitalize="characters" spellcheck="false" enterkeyhint="search" maxlength={LENGTH + 2} readonly={connecting} />
    </div>
    <p class="bad" role="alert">{problem}</p>
    {#if found}
      <div class="found">
        <Icon name="tv" size={28} />
        <div><b>{found.name}</b><p>Asking from {found.address}</p></div>
      </div>
      <p class="soft">It will be signed in as <b>{session.me?.name ?? 'Owner'}</b>. Connect it only if this code is on a screen in front of you.</p>
      <div class="actions">
        <Button label="Connect" tone="main" size="l" {busy} onclick={() => ask('confirm', plain(code))} />
        <Button label="Cancel" size="l" disabled={connecting} onclick={() => typed('')} />
      </div>
    {/if}
  </form>
{/if}

<style>
  form {
    display: grid;
    gap: 1rem;
    max-width: 24rem;
  }

  .soft,
  .found p,
  .done p {
    color: var(--soft);
  }

  .code :global(input) {
    height: 4.5rem;
    font: 640 2.25rem var(--font-title);
    letter-spacing: 0.3em;
    text-transform: uppercase;
    text-align: center;
    text-indent: 0.3em;
  }

  .bad {
    min-height: 1.25rem;
    margin-top: -0.5rem;
    font-size: var(--text-s);
    color: var(--danger);
  }

  .found {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 1rem 0;
    border-block: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .found p {
    font-size: var(--text-s);
  }

  b {
    font-weight: 560;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.75rem;
  }

  .done {
    display: grid;
    justify-items: start;
    gap: 0.75rem;
    padding-top: 0.5rem;
    overflow-wrap: anywhere;
  }

  .done > :global(svg) {
    color: var(--accent);
  }

  .done p:not(.bad) {
    margin-bottom: 0.5rem;
  }

  .done .bad {
    margin-top: 0;
    color: var(--danger);
  }
</style>
