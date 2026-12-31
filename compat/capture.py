import sys,json,os,re,urllib.request,urllib.error,concurrent.futures as cf
base,out=sys.argv[1],sys.argv[2]; os.makedirs(out,exist_ok=True)
def get(p,j=True,m='GET'):
    r=urllib.request.Request(base+p,method=m,headers={'X-Plex-Client-Identifier':'cap','X-Plex-Product':'cap',**({'Accept':'application/json'} if j else {'Accept':'application/xml'})})
    try:
        x=urllib.request.urlopen(r,timeout=15); return x.status,dict(x.headers),x.read(3_000_000)
    except urllib.error.HTTPError as e: return e.code,dict(e.headers),e.read()
    except Exception as e: return 0,{},str(e).encode()
def J(p): return json.loads(get(p)[2])['MediaContainer']
S={}
for d in J('/library/sections')['Directory']: S[d['title']]=d['key']
def first(sec,t,title=None):
    for m in J(f'/library/sections/{S[sec]}/all?type={t}').get('Metadata',[]):
        if title is None or m['title']==title: return m['ratingKey']
mv=first('Films',1,'Blade Runner 2049') or first('Films',1); sh=first('Series',2,'Severance'); se=J(f'/library/metadata/{sh}/children')['Metadata'][0]['ratingKey']; ep=J(f'/library/metadata/{se}/children')['Metadata'][0]['ratingKey']
ar=first('Music',8); al=first('Music',9); tr=first('Music',10); ph=first('Photos',14) 
F,T,Mu,P=S['Films'],S['Series'],S['Music'],S['Photos']
part=J(f'/library/metadata/{mv}')['Metadata'][0]['Media'][0]['Part'][0]
urls=['/','/identity','/:/prefs','/:/prefs/get?id=FriendlyName','/:/settings','/activities','/butler','/hubs','/hubs/continueWatching','/hubs/promoted','/hubs/home','/hubs/home/recentlyAdded?type=1','/hubs/popularInLibraries',f'/hubs/items?identifier=movie.recentlyadded.{F}',
 f'/hubs/metadata/{mv}',f'/hubs/metadata/{mv}/related',f'/hubs/metadata/{ep}/postplay','/hubs/search?query=dune','/hubs/search?query=ryan','/hubs/search/voice?query=dune','/library/search?query=dune','/search?query=dune',
 '/library','/library/all?type=1','/library/sections','/library/sections/all','/library/onDeck','/library/recentlyAdded','/library/sections/prefs?type=1&agent=tv.plex.agents.movie','/library/tags?type=1','/library/randomArtwork','/library/collections',
 '/media/providers','/media/providers/metadata','/media/providers/metadata/group','/media/subscriptions','/media/subscriptions/scheduled','/media/grabbers','/media/grabbers/devices','/livetv/dvrs','/livetv/sessions','/livetv/epg/countries','/livetv/epg/languages','/myplex/account','/playlists','/playQueues/1','/security/resources?source=server://x','/security/token?type=delegation&scope=all','/status/sessions','/status/sessions/history/all','/status/sessions/background','/statistics/bandwidth?timespan=6','/statistics/resources?timespan=6','/statistics/media','/updater/status','/system','/system/agents','/system/agents?mediaType=1','/system/scanners/1','/system/settings','/servers','/clients','/devices','/accounts','/accounts/1','/transcode/sessions','/channels/all','/player/timeline/poll','/services/browse','/services/browse?includeFiles=1','/services/ultrablur/colors?url=/library/metadata/%s/thumb/1'%mv,'/sync/items','/sync/queue','/sync/refreshSynclists','/sync','/diagnostics','/resources','/music/:/transcode','/video/:/transcode','/photo/:/transcode']
for k in (F,T,Mu,P):
    for s in ['','/all','/filters','/sorts','/firstCharacters','/firstCharacter','/prefs','/collections','/playlists','/common?type=1','/location','/folder','/categories','/timeline','/allLeaves','/albums','/arts','/cluster','/moment','/onDeck','/recentlyAdded','/recentlyViewed','/newest','/unwatched','/search?type=1&query=d','/autocomplete?type=1&query=d','/hubs','/agents','/all?includeMeta=1&X-Plex-Container-Start=0&X-Plex-Container-Size=2','/all?X-Plex-Container-Start=0&X-Plex-Container-Size=2']: urls.append(f'/library/sections/{k}{s}')
    urls+= [f'/hubs/sections/{k}',f'/hubs/sections/{k}/manage']
for f in 'genre year decade contentRating collection director actor writer producer country studio resolution label audioLayout videoCodec audioCodec subtitleCodec audioLanguage subtitleLanguage editionTitle hdr location'.split(): urls.append(f'/library/sections/{F}/{f}?type=1')
urls+=[f'/library/sections/{F}/{x}' for x in ['all?type=1&sort=year:desc&year>=2020','all?type=1&genre=1','all?type=1&unwatched=1','all?type=1&title=the','all?type=1&resolution=1080','all?type=1&group=title','all?includeGuids=1&type=1']]+[f'/library/sections/{T}/{x}' for x in ['all?type=2','all?type=3','all?type=4','genre','network?type=2','all?type=2&unwatchedLeaves=1','filters?type=4','sorts?type=4']]
inc='?includeConcerts=1&includeExtras=1&includeOnDeck=1&includePopularLeaves=1&includePreferences=1&includeReviews=1&includeChapters=1&includeStations=1&includeExternalMedia=1&asyncAugmentMetadata=1&asyncCheckFiles=1&asyncRefreshAnalysis=1&asyncRefreshLocalMediaAgent=1&includeMarkers=1&includeRelated=1&checkFiles=1'
for k in (mv,sh,se,ep,ar,al,tr,ph):
    urls+= [f'/library/metadata/{k}',f'/library/metadata/{k}{inc}']+[f'/library/metadata/{k}/{x}' for x in 'children grandchildren allLeaves extras related similar tree posters arts themes banners clearLogos squareArts matches users/top nearest reviews onDeck'.split()]
urls+=[f'/library/metadata/{mv},{sh}','/library/metadata/99999999','/library/sections/999/all','/nope',f'/library/parts/{part["id"]}/indexes/sd',f'/library/people/1',f'/library/people/1/media']
prof='&path=/library/metadata/%s&mediaIndex=0&partIndex=0&protocol=hls&directPlay=1&directStream=1&fastSeek=1&videoQuality=100&maxVideoBitrate=20000&session=abc&X-Plex-Client-Profile-Extra=add-transcode-target(type=videoProfile%%26context=streaming%%26protocol=hls%%26container=mpegts%%26videoCodec=h264%%26audioCodec=aac)&X-Plex-Platform=Chrome&X-Plex-Client-Identifier=cap'%mv
urls+=['/video/:/transcode/universal/decision?hasMDE=1'+prof,'/video/:/transcode/universal/start.m3u8?x=1'+prof.replace('directPlay=1','directPlay=0')]
idx={}
def one(iu):
    i,u=iu; r={}
    for j,e in((True,'json'),(False,'xml')):
        s,h,b=get(u,j); fn=f'{i:03d}.{e}'; open(f'{out}/{fn}','wb').write(b); r[e]=[s,h.get('Content-Type'),len(b)]
    return i,u,r
with cf.ThreadPoolExecutor(8) as ex:
    for i,u,r in ex.map(one,enumerate(urls)): idx[i]={'url':u,**r}
json.dump({'ids':dict(mv=mv,sh=sh,se=se,ep=ep,ar=ar,al=al,tr=tr,ph=ph,**S),'r':idx},open(f'{out}/index.json','w'),indent=0)
for i,v in idx.items(): print(i,v['json'],v['xml'][0],v['url'][:90])
