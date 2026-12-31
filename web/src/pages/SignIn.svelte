<script lang="ts">
  import { fade } from 'svelte/transition';
  import { get, send, setToken } from '../lib/api';
  import { start } from '../lib/session.svelte';
  import Button from '../parts/Button.svelte';
  import Field from '../parts/Field.svelte';

  let name = $state('');
  let password = $state('');
  let code = $state('');
  let first = $state<boolean | null>(null);
  let asksCode = $state(false);
  let problem = $state('');
  let busy = $state(false);

  get('/symplex/setup')
    .then((answer) => {
      first = Boolean(answer.needed);
      asksCode = first && Boolean(answer.code);
    })
    .catch(() => (first = false));

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim() || !password || (asksCode && !code.trim())) return void (problem = 'Fill in every field.');
    if (first && password.length < 8) return void (problem = 'Use at least 8 characters for the password.');
    busy = true;
    problem = '';
    try {
      const answer = (await send('POST', first ? '/symplex/setup' : '/symplex/sign-in', {}, { name: name.trim(), password, code: code.trim() || undefined })) as unknown as { token: string };
      setToken(answer.token);
      await start();
    } catch (error) {
      const status = (error as { status?: number }).status;
      problem = status === 401 ? 'That name and password do not match.' : status === 403 && first ? 'That setup code is not right.' : status === 429 ? 'Too many tries. Wait a minute, then try again.' : (error as Error).message;
    } finally {
      busy = false;
    }
  }
</script>

<svelte:head><title>Sign in · SymPlex</title></svelte:head>

<main>
  {#if first !== null}
    <form onsubmit={submit} in:fade={{ duration: 300 }}>
      <img src="/web/logo.svg" alt="" width="64" height="64" />
      <h1>{first ? 'Welcome to SymPlex' : 'Welcome back'}</h1>
      <p>{first ? 'Create the owner of this server. It stays on this computer.' : 'Sign in to your server.'}</p>
      <Field label="Name" bind:value={name} autocomplete="username" autocapitalize="off" />
      <Field label="Password" kind="password" bind:value={password} autocomplete={first ? 'new-password' : 'current-password'} />
      {#if asksCode}
        <Field label="Setup code" bind:value={code} autocomplete="off" autocapitalize="off" />
        <p class="hint">You find it in the server's log. It shows that this server is yours.</p>
      {/if}
      <p class="bad" role="alert">{problem || '\u00a0'}</p>
      <Button label={first ? 'Create owner' : 'Sign in'} type="submit" tone="main" size="l" {busy} />
    </form>
  {/if}
</main>

<style>
  main {
    min-height: 100dvh;
    display: grid;
    place-items: center;
    padding: 1.5rem;
  }

  form {
    width: min(22rem, 100%);
    display: grid;
    gap: 1rem;
  }

  h1 {
    margin-top: 0.75rem;
    font-size: var(--text-2xl);
  }

  p {
    color: var(--soft);
  }

  .hint {
    margin-top: -0.5rem;
    font-size: var(--text-s);
  }

  .bad {
    font-size: var(--text-s);
    color: var(--danger);
  }
</style>
