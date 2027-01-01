<script lang="ts">
  import { ApiError, get, send } from '../../lib/api';
  import { ago, count } from '../../lib/format';
  import { loadTv, session } from '../../lib/session.svelte';
  import { report, toast } from '../../lib/toast.svelte';
  import type { Dvr, Tuner } from '../../lib/tv.svelte';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Field from '../Field.svelte';
  import Icon from '../Icon.svelte';
  import Menu from '../Menu.svelte';
  import SettingRow from '../SettingRow.svelte';
  import Switch from '../Switch.svelte';

  type Found = { identifier: string; name: string; hd: boolean };
  type Station = { key: string; title: string; channelVcn: string };

  const PREFIX = 'lineup://tv.plex.providers.epg.xmltv/';

  let adding = $state<Dvr | 'new' | null>(null);
  let tuner = $state('');
  let guide = $state('');
  let problem = $state('');
  let busy = $state('');
  let removing = $state<Dvr | null>(null);
  let sorting = $state<{ tuner: Tuner; found: Found[]; stations: Station[]; on: Record<string, boolean>; station: Record<string, string> } | null>(null);

  const dvrs = $derived(session.tv);
  const guideOf = (dvr: Dvr) => decodeURIComponent((dvr.lineup ?? '').replace(PREFIX, '').split('#')[0]!);
  const matched = (t: Tuner) => t.ChannelMapping?.length ?? 0;

  function begin(target: Dvr | 'new') {
    adding = target;
    tuner = guide = problem = '';
  }

  async function connect() {
    problem = '';
    if (!tuner.trim()) return void (problem = 'Enter the address of your tuner or channel list.');
    if (adding === 'new' && !guide.trim()) return void (problem = 'Enter the address of your TV guide.');
    try {
      busy = 'Looking for the tuner';
      const device = ((await send('POST', '/media/grabbers/devices', { uri: tuner.trim() }))?.Device as Tuner[])[0]!;
      busy = 'Reading the guide';
      if (adding === 'new') {
        const lineup = `${PREFIX}${encodeURIComponent(guide.trim())}#TV guide`;
        const made = await send('POST', '/livetv/dvrs', { lineup, device: device.uuid, language: 'eng' });
        const dvr = (made?.Dvr as Dvr[] | undefined)?.[0];
        if (!dvr) throw new Error(String(made?.message ?? 'Live TV could not be set up'));
        if (!dvr.refreshedAt) problem = 'The tuner works, but the guide could not be read. Check its address, then add it again.';
        if (problem) {
          await send('DELETE', `/livetv/dvrs/${dvr.key}`);
          return;
        }
      } else if (adding) await send('PUT', `/livetv/dvrs/${adding.key}/devices/${device.key}`);
      await loadTv();
      toast('Live TV is ready');
      adding = null;
    } catch (error) {
      problem = error instanceof ApiError && error.status === 404 ? 'Nothing answered there. Check the address, and that this server can reach it.' : (error as Error).message;
    } finally {
      busy = '';
    }
  }

  async function act(run: () => Promise<unknown>, done: string) {
    try {
      await run();
      await loadTv();
      toast(done);
    } catch (error) {
      report(error);
    }
  }

  async function sort(dvr: Dvr, chosen: Tuner) {
    try {
      const [found, stations] = await Promise.all([get(`/media/grabbers/devices/${chosen.key}/channels`), get('/livetv/epg/channels', { lineup: dvr.lineup })]);
      const list = (found.DeviceChannel as Found[] | undefined) ?? [];
      const known = new Map(chosen.ChannelMapping?.map((m) => [m.deviceIdentifier, m]));
      sorting = {
        tuner: chosen,
        found: list,
        stations: (stations.Channel as Station[] | undefined) ?? [],
        on: Object.fromEntries(list.map((c) => [c.identifier, known.get(c.identifier)?.enabled !== '0'])),
        station: Object.fromEntries(list.map((c) => [c.identifier, known.get(c.identifier)?.channelKey ?? ''])),
      };
    } catch (error) {
      report(error);
    }
  }

  async function keepSorting() {
    if (!sorting) return;
    const { tuner: chosen, on, station } = sorting;
    const params: Record<string, string> = Object.fromEntries(Object.entries(station).map(([id, key]) => [`channelMapping[${id}]`, key]));
    const cleared = Object.entries(station).filter(([, key]) => !key).map(([id]) => `channelMapping[${encodeURIComponent(id)}]=`);
    params.channelsEnabled = Object.keys(on).filter((id) => on[id]).join(',') || ' ';
    await act(() => send('PUT', `/media/grabbers/devices/${chosen.key}/channelmap${cleared.length ? `?${cleared.join('&')}` : ''}`, params), 'Channels saved');
    sorting = null;
  }

  async function save(dvr: Dvr, id: string, value: string) {
    const setting = dvr.Setting?.find((s) => s.id === id);
    if (!setting) return;
    const old = setting.value;
    setting.value = value;
    try {
      await send('PUT', `/livetv/dvrs/${dvr.key}/prefs`, { [id]: value });
    } catch (error) {
      setting.value = old;
      report(error);
    }
  }
</script>

{#each dvrs as dvr (dvr.key)}
  <section>
    {#each dvr.Device ?? [] as device (device.key)}
      <div class="line">
        <Icon name="radio-tower" size={24} />
        <div class="grow"><b>{device.title}</b><p class="clip">{[count(device.tuners, 'tuner'), `${count(matched(device), 'channel')} with a guide`, device.uri].filter(Boolean).join(' · ')}</p></div>
        <Menu
          entries={[
            { label: 'Choose channels', icon: 'list', run: () => sort(dvr, device) },
            { label: 'Look for new channels', icon: 'refresh-cw', run: () => act(() => send('POST', `/media/grabbers/devices/${device.key}/scan`), 'Looking for channels') },
            'line',
            { label: 'Remove tuner', icon: 'trash-2', danger: true, run: () => act(() => send('DELETE', `/media/grabbers/devices/${device.key}`), `Removed ${device.title}`) },
          ]}
        >
          {#snippet trigger({ open })}<Button icon="ellipsis" label={`More for ${device.title}`} text={false} tone="bare" onclick={open} />{/snippet}
        </Menu>
      </div>
    {/each}
    <div class="line">
      <Icon name="calendar" size={24} />
      <div class="grow"><b>{dvr.lineupTitle}</b><p class="clip">{guideOf(dvr)}</p></div>
      <span class="when">{dvr.refreshedAt ? `Updated ${ago(dvr.refreshedAt)}` : 'Not read yet'}</span>
      <Button icon="refresh-cw" label="Update the guide" text={false} tone="bare" onclick={() => act(() => send('POST', `/livetv/dvrs/${dvr.key}/reloadGuide`), 'Updating the guide')} />
    </div>
    <div class="add">
      <Button icon="plus" label="Add another tuner" onclick={() => begin(dvr)} />
      <Button icon="trash-2" label="Remove Live TV" tone="danger" onclick={() => (removing = dvr)} />
    </div>
  </section>
  {#if dvr.Setting?.length}
    <section>
      <h3>Recordings</h3>
      {#each dvr.Setting as setting (setting.id)}<SettingRow {setting} save={(id, value) => save(dvr, id, value)} />{/each}
    </section>
  {/if}
{:else}
  <section class="empty">
    <Icon name="radio-tower" size={36} />
    <h3>Watch and record TV</h3>
    <p>You need a tuner on your network, such as an HDHomeRun, or a channel list (M3U) from your provider. You also need a TV guide in XMLTV format.</p>
    <Button icon="plus" label="Set up Live TV" tone="main" onclick={() => begin('new')} />
  </section>
{/each}

{#if adding}
  <Dialog title={adding === 'new' ? 'Set up Live TV' : 'Add a tuner'} close={() => (adding = null)}>
    <form id="tv-setup" onsubmit={(event) => { event.preventDefault(); void connect(); }}>
      <Field label="Tuner or channel list" bind:value={tuner} placeholder="192.168.1.50" hint="The address of an HDHomeRun, a link to an M3U list, or the path of an M3U file on the server." autocomplete="off" />
      {#if adding === 'new'}<Field label="TV guide" bind:value={guide} placeholder="https://example.com/guide.xml" hint="A link to an XMLTV guide, or its path on the server. Compressed guides (.gz) work too." autocomplete="off" />{/if}
      {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
    </form>
    {#snippet footer()}<Button label="Cancel" onclick={() => (adding = null)} /><Button label={busy || 'Connect'} tone="main" busy={!!busy} type="submit" form="tv-setup" />{/snippet}
  </Dialog>
{/if}

{#if sorting}
  <Dialog title="Channels" wide close={() => (sorting = null)}>
    {#each sorting.found as channel (channel.identifier)}
      <div class="channel">
        <span class="numbers">{channel.identifier}</span>
        <b class="clip">{channel.name}</b>
        <select aria-label={`Guide for ${channel.name}`} bind:value={sorting.station[channel.identifier]}>
          <option value="">No guide</option>
          {#each sorting.stations as station (station.key)}<option value={station.key}>{station.title}</option>{/each}
        </select>
        <Switch on={sorting.on[channel.identifier]!} label={`Show ${channel.name}`} change={(value) => (sorting!.on[channel.identifier] = value)} />
      </div>
    {/each}
    {#snippet footer()}<Button label="Cancel" onclick={() => (sorting = null)} /><Button label="Save channels" tone="main" onclick={keepSorting} />{/snippet}
  </Dialog>
{/if}

{#if removing}
  <Dialog title="Remove Live TV?" close={() => (removing = null)}>
    <p>The guide goes away and planned recordings stop. Finished recordings stay in your library.</p>
    {#snippet footer()}
      <Button label="Keep" onclick={() => (removing = null)} />
      <Button icon="trash-2" label="Remove Live TV" tone="danger" onclick={async () => { const dvr = removing!; removing = null; await act(async () => { for (const device of dvr.Device ?? []) await send('DELETE', `/media/grabbers/devices/${device.key}`); await send('DELETE', `/livetv/dvrs/${dvr.key}`); }, 'Live TV removed'); }} />
    {/snippet}
  </Dialog>
{/if}

<style>
  section {
    margin-bottom: 2.5rem;
  }

  h3 {
    margin-bottom: 0.5rem;
    font-size: var(--text-l);
  }

  .line {
    display: flex;
    align-items: center;
    gap: 1rem;
    min-height: 4.5rem;
  }

  .line + .line {
    border-top: 1px solid var(--line);
  }

  .line > :global(svg) {
    flex: none;
    color: var(--faint);
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  p,
  .when {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .when {
    flex: none;
  }

  .add {
    display: flex;
    flex-wrap: wrap;
    gap: 0.625rem;
    margin-top: 0.75rem;
  }

  .empty {
    display: grid;
    justify-items: start;
    gap: 0.75rem;
    padding: 1rem 0;
  }

  .empty > :global(svg) {
    color: var(--faint);
  }

  .empty p {
    max-width: 34rem;
    margin-bottom: 0.5rem;
    font-size: var(--text-m);
  }

  form {
    display: grid;
    gap: 1.125rem;
  }

  .problem {
    color: var(--danger);
  }

  .channel {
    display: grid;
    grid-template-columns: 3rem minmax(0, 1fr) minmax(0, 14rem) auto;
    align-items: center;
    gap: 0.875rem;
    min-height: 3.5rem;
  }

  .channel + .channel {
    border-top: 1px solid var(--line);
  }

  .channel span {
    font-size: var(--text-s);
    color: var(--soft);
  }

  select {
    appearance: none;
    width: 100%;
    height: var(--control);
    padding: 0 2.25rem 0 0.75rem;
    border: 0;
    border-radius: var(--round-m);
    background: linear-gradient(45deg, transparent 50%, var(--faint) 50%) right 1.125rem center / 0.3125rem 0.3125rem no-repeat, linear-gradient(-45deg, transparent 50%, var(--faint) 50%) right 0.8125rem center / 0.3125rem 0.3125rem no-repeat, var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
    text-overflow: ellipsis;
  }

  @media (max-width: 560px) {
    .when {
      display: none;
    }

    .channel {
      grid-template-columns: 2.5rem minmax(0, 1fr) auto;
      padding: 0.5rem 0;
    }

    .channel select {
      grid-area: 2 / 2;
    }
  }
</style>
