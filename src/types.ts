export interface MenyooStatus {
  installed: boolean;
  enabled: boolean;
  dxgi_exists: boolean;
  version: string | null;
  language: string | null;
}

export interface OptiScalerStatus {
  installed: boolean;
  enabled: boolean;
  d3d12_exists: boolean;
  ini_exists: boolean;
  load_asi_plugins: boolean;
  overlay_menu: boolean;
}

export interface MfgStatus {
  installed: boolean;
  enabled: boolean;
  asi_exists: boolean;
  sha256_prefix: string | null;
}

export interface PackagesStatus {
  found: boolean;
  path: string | null;
  menyoo_ver: string | null;
  optiscaler_ver: string | null;
  mfg_ver: string | null;
}

export interface SavesStatus {
  path: string;
  exists: boolean;
  file_count: number;
  total_bytes: number;
  last_modified: string | null;
}

export interface AppStatus {
  vodka_dir: string | null;
  vodka_exe_exists: boolean;
  vodka_version: string | null;
  data_dir: string | null;
  menyoo: MenyooStatus;
  optiscaler: OptiScalerStatus;
  mfg: MfgStatus;
  packages: PackagesStatus;
  saves: SavesStatus;
}

export interface InstallResult {
  success: boolean;
  message: string;
  copied_files: number;
  backed_up: string[];
  preserved: string[];
}

export interface UpdateItem {
  id: string;
  name: string;
  installed_version: string | null;
  latest_version: string | null;
  has_update: boolean;
  can_update: boolean;
  download_url: string | null;
  asset_name: string | null;
  notes: string | null;
  error: string | null;
}

export interface SaveOpResult {
  path: string;
  file_count: number;
  total_bytes: number;
  backup_path: string | null;
  message: string;
}

export interface ManagedMod {
  id: string;
  name: string;
  repo: string;
  url: string;
  description: string;
  version: string;
  latest_version: string;
  has_update: boolean;
  asset_name: string;
  download_url: string;
  installed_files: string[];
  installed_at: string;
  error: string | null;
}

export interface DetectedMod {
  name: string;
  rel_path: string;
  kind: string;
  size_bytes: number;
  enabled: boolean;
}

export interface LauncherPrefs {
  vodka_dir: string | null;
  save_dir_override: string | null;
  snapshot_dir: string | null;
  cache_dir_override: string | null;
  auto_backup_on_exit: boolean;
  close_behavior: 'ask' | 'tray' | 'exit';
}

export interface DiagCheck {
  id: string;
  label: string;
  status: 'ok' | 'warn' | 'error';
  detail: string;
}

export interface DiagnosticsReport {
  summary: string;
  has_error: boolean;
  has_warn: boolean;
  checks: DiagCheck[];
  optiscaler_errors: string[];
  menyoo_errors: string[];
  log_dir: string;
}
