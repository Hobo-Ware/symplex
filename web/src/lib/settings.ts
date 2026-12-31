const USELESS = new Set(['sendCrashReports', 'iTunesSharingEnabled', 'iTunesLibraryXmlPath', 'AllowLegacyAgents', 'CinemaTrailersFromTheater', 'CinemaTrailersFromBluRay', 'CinemaTrailersIncludeEnglish', 'RelayEnabled', 'ButlerUpdateChannel', 'DatabaseCacheSize', 'CinemaTrailersType', 'CinemaTrailersFromLibrary', 'CinemaTrailersPrerollID', 'GlobalMusicVideoPath', 'SmartShuffleMusic', 'IPNetworkType', 'PreferredNetworkInterface', 'DisableTLSv1_0', 'customCertificateDomain', 'DownloadsTempDirectory', 'TranscoderH264BackgroundPreset', 'OptimizerTranscodeCountLimit', 'GenerateChapterThumbBehavior', 'LoudnessAnalysisBehavior', 'DlnaClientPreferences', 'DlnaReportTimeline', 'DlnaDeviceDiscoveryInterval']);

const LABELS: Record<string, string> = {
  FriendlyName: 'Server name',
  FSEventLibraryUpdatesEnabled: 'Notice new files by itself',
  FSEventLibraryPartialScanEnabled: 'Only scan the folder that changed',
  watchMusicSections: 'Watch music folders too',
  ScheduledLibraryUpdatesEnabled: 'Scan at fixed times',
  ScheduledLibraryUpdateInterval: 'How often to scan',
  autoEmptyTrash: 'Remove missing titles after a scan',
  allowMediaDeletion: 'Allow deleting files',
  OnDeckWindow: 'Weeks in Continue Watching',
  OnDeckLimit: 'Most titles in Continue Watching',
  OnDeckIncludePremieres: 'Offer new seasons in Continue Watching',
  LibraryVideoPlayedThreshold: 'Counts as watched at',
  ScannerLowPriority: 'Scan gently',
  GenerateBIFBehavior: 'Make seek previews',
  LocationVisibility: 'Who can see file locations',
  TranscoderQuality: 'Conversion quality',
  TranscoderTempDirectory: 'Folder for converted parts',
  TranscoderThrottleBuffer: 'Seconds to convert ahead',
  TranscoderCanOnlyRemuxVideo: 'Never convert the picture',
  '_CPU-TranscodeCountLimit': 'Most conversions at once on the processor',
  customCertificatePath: 'Own certificate file',
  customCertificateKey: 'Certificate password',
  GdmEnabled: 'Let apps find this server',
  customConnections: 'Other addresses of this server',
  allowedNetworks: 'Networks that need no sign-in',
  WebHooksEnabled: 'Webhooks',
  DlnaEnabled: 'Share with older TVs (DLNA)',
  DlnaDefaultProtocolInfo: 'Formats offered to unknown devices',
  DlnaAnnouncementLeaseTime: 'Seconds an announcement stays valid',
  DlnaDescriptionIcons: 'Icon formats',
  logDebug: 'Detailed log',
  LogVerbose: 'Log everything',
  ButlerStartHour: 'Upkeep starts at',
  ButlerEndHour: 'Upkeep stops at',
  ButlerTaskBackupDatabase: 'Back up the database every three days',
  ButlerDatabaseBackupPath: 'Folder for backups',
  ButlerTaskOptimizeDatabase: 'Tidy the database every week',
  ButlerTaskCleanOldBundles: 'Remove unused pictures every week',
  ButlerTaskCleanOldCacheFiles: 'Clear old cache files every week',
  ButlerTaskRefreshLocalMedia: 'Read local pictures and subtitles again every three days',
  ButlerTaskRefreshLibraries: 'Scan all libraries during upkeep',
  ButlerTaskUpgradeMediaAnalysis: 'Read files again when SymPlex can see more in them',
  ButlerTaskRefreshPeriodicMetadata: 'Refresh descriptions and pictures now and then',
  ButlerTaskDeepMediaAnalysis: 'Study whole files for slow connections',
};

const CHOICES: Record<string, string> = { 'All movies': 'All films', 'Only unwatched movies': 'Films you have not watched' };

export const isUseful = (id: string) => !USELESS.has(id);
export const labelOf = (id: string, given: string) => LABELS[id] ?? given;
export const choiceOf = (name: string) => CHOICES[name] ?? name.charAt(0).toUpperCase() + name.slice(1);
