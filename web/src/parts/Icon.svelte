<script lang="ts" module>
  const files = import.meta.glob(
    '../../node_modules/lucide-static/icons/{house,film,tv,music,image,folder,search,list-music,list-video,settings,play,pause,plus,check,x,ellipsis,ellipsis-vertical,chevron-left,chevron-right,chevron-down,chevron-up,arrow-left,arrow-up-down,sliders-horizontal,layout-grid,list,star,heart,eye,eye-off,refresh-cw,trash-2,pencil,download,captions,audio-lines,volume-2,volume-1,volume-x,maximize,minimize,picture-in-picture-2,skip-forward,skip-back,rotate-ccw,rotate-cw,gauge,info,users,user,user-plus,log-out,sun,moon,monitor,activity,server,hard-drive,cpu,network,wrench,shuffle,repeat,repeat-1,library,layers,calendar,clock,badge-check,triangle-alert,circle-alert,wifi-off,sparkles,clapperboard,radio-tower,radio,disc-3,mic-vocal,copy,external-link,share-2,link,upload,folder-open,folder-plus,circle-check,circle,circle-play,lock,lock-open,history,chart-column,antenna,panel-left,popcorn,bookmark,thumbs-up,languages,menu,grip-vertical,merge,split,camera,map-pin,timer,zap,power,globe,shield,key-round,ticket,unlink,keyboard}.svg',
    { query: '?raw', import: 'default', eager: true },
  ) as Record<string, string>;
  const shapes = new Map(
    Object.entries(files).map(([path, svg]) => [path.split('/').pop()!.replace('.svg', ''), svg.slice(svg.indexOf('>', svg.indexOf('<svg')) + 1, svg.lastIndexOf('</svg>'))]),
  );
</script>

<script lang="ts">
  let { name, size = 20, fill = false }: { name: string; size?: number; fill?: boolean } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill={fill ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {@html shapes.get(name) ?? ''}
</svg>

<style>
  svg {
    flex: none;
  }
</style>
