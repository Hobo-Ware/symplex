<script lang="ts">
  import { get, send } from '../lib/api';
  import { session } from '../lib/session.svelte';
  import { report, toast } from '../lib/toast.svelte';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Field from './Field.svelte';
  import Icon from './Icon.svelte';
  import Switch from './Switch.svelte';

  type User = { id: number; name: string; admin: boolean; sections: number[] | null };

  let users = $state<User[] | null>(null);
  let failure = $state('');
  let open = $state<{ id?: number; name: string; password: string; all: boolean; sections: number[]; admin: boolean } | null>(null);
  let problem = $state('');
  let busy = $state(false);

  async function load() {
    failure = '';
    try {
      users = ((await get('/symplex/users')) as unknown as { users: User[] }).users;
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  void load();

  const edit = (user?: User) => {
    problem = '';
    open = { id: user?.id, name: user?.name ?? '', password: '', all: !user?.sections, sections: [...(user?.sections ?? [])], admin: user?.admin ?? false };
  };

  async function save() {
    if (!open) return;
    if (!open.name.trim()) return void (problem = 'Give this person a name.');
    if (!open.id && open.password.length < 8) return void (problem = 'Use at least 8 characters for the password.');
    busy = true;
    problem = '';
    const body = { name: open.name.trim(), ...(open.password ? { password: open.password } : {}), admin: open.admin, sections: open.all ? null : open.sections };
    try {
      await send(open.id ? 'PUT' : 'POST', open.id ? `/symplex/users/${open.id}` : '/symplex/users', {}, body);
      toast(`Saved ${body.name}`);
      open = null;
      await load();
    } catch (error) {
      problem = (error as Error).message;
    } finally {
      busy = false;
    }
  }

  async function remove() {
    if (!open?.id) return;
    try {
      await send('DELETE', `/symplex/users/${open.id}`);
      toast(`Removed ${open.name}`);
      open = null;
      await load();
    } catch (error) {
      report(error);
    }
  }
</script>

{#if failure}
  <p class="soft">{failure}</p>
{:else}
  <p class="soft">Everyone gets their own watch history, ratings and lists.</p>
  <ul>
    {#if users && !users.length}
      <li class="only"><span class="face" aria-hidden="true">{(session.me?.name ?? 'O').slice(0, 1).toUpperCase()}</span><span class="words"><b>{session.me?.name ?? 'Owner'}</b><small>{session.claimed ? 'You.' : 'You. Nobody has to sign in on your home network until you add a person.'}</small></span></li>
    {/if}
    {#each users ?? [] as user (user.id)}
      <li>
        <button onclick={() => edit(user)}>
          <span class="face" aria-hidden="true">{user.name.slice(0, 1).toUpperCase()}</span>
          <span class="words"><b>{user.name}</b><small>{user.admin ? 'Can change everything' : user.sections ? user.sections.map((id) => session.sections.find((s) => s.key === String(id))?.title).filter(Boolean).join(', ') || 'No libraries yet' : 'All libraries'}</small></span>
          <Icon name="chevron-right" size={18} />
        </button>
      </li>
    {/each}
  </ul>
  <Button icon="user-plus" label="Add a person" tone="main" onclick={() => edit()} />
{/if}

{#if open}
  <Dialog title={open.id ? `Edit ${open.name}` : 'Add a person'} close={() => (open = null)}>
    <div class="form">
      <Field label="Name" bind:value={open.name} autocomplete="off" />
      <Field label={open.id ? 'New password' : 'Password'} kind="password" bind:value={open.password} autocomplete="new-password" hint={open.id ? 'Leave empty to keep the current one.' : 'At least 8 characters.'} />
      <div class="line"><span>Can change settings and delete media</span><Switch on={open.admin} label="Can change settings and delete media" change={(value) => (open!.admin = value)} /></div>
      {#if !open.admin}
        <div class="line"><span>Can see every library</span><Switch on={open.all} label="Can see every library" change={(value) => (open!.all = value)} /></div>
        {#if !open.all}
          {#each session.sections as section (section.key)}
            {const id = $derived(Number(section.key))}
            <div class="line inner"><span>{section.title}</span><Switch on={open.sections.includes(id)} label={section.title} change={(value) => (open!.sections = value ? [...open!.sections, id] : open!.sections.filter((s) => s !== id))} /></div>
          {/each}
        {/if}
      {/if}
      {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
    </div>
    {#snippet footer()}
      {#if open?.id && open.id !== session.me?.id}<Button icon="trash-2" label="Remove" tone="danger" onclick={remove} />{/if}
      <Button icon="check" label="Save" tone="main" {busy} onclick={save} />
    {/snippet}
  </Dialog>
{/if}

<style>
  .soft {
    color: var(--soft);
  }

  ul {
    margin: 0.75rem -0.75rem 1.25rem;
    min-height: 4rem;
  }

  .only,
  li button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.75rem;
    border-radius: var(--round-l);
    text-align: start;
  }

  li button:hover {
    background: var(--wash);
  }

  .face {
    width: 2.5rem;
    height: 2.5rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--wash-strong);
    font: 640 var(--text-l) var(--font-title);
  }

  .words {
    flex: 1;
    display: grid;
  }

  b {
    font-weight: 560;
  }

  small {
    color: var(--faint);
    font-size: var(--text-s);
  }

  .form {
    display: grid;
    gap: 1rem;
  }

  .line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    min-height: 2.25rem;
    font-weight: 520;
  }

  .inner {
    padding-left: 1.25rem;
    font-weight: 440;
  }

  .bad {
    color: var(--danger);
  }
</style>
