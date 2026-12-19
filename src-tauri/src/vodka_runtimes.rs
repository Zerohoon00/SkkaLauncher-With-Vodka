// src-tauri/src/vodka_runtimes.rs
// VODKA v0.8.1 runtime manifest parity (exact member paths, renames & SHA-256 verification)

use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;
use tempfile::NamedTempFile;
use zip::ZipArchive;

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;
const NR_ARCHIVE_SIZE: u64 = 745_405_590;
const NR_MAX_MEMBER: u64 = 276_162_560;
const NR_ARCHIVE_URL: &str =
    "https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip";
const NR_ARCHIVE_PIN: &str =
    "ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4";

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub installed: bool,
    pub optional: bool,
    pub file_count: usize,
    pub size_bytes: u64,
    pub install_url: String,
}

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
    },
    Files {
        base: &'static str,
    },
}

struct RuntimeSpec {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    folder: &'static str,
    optional: bool,
    is_nr: bool,
    source: Source,
    members: &'static [Member],
}

const RUNTIMES: &[RuntimeSpec] = &[
    RuntimeSpec {
        id: "agility",
        name: "Direct3D 12 Agility SDK 1.620.2",
        description: "Microsoft D3D12 런타임 (D3D12Core.dll)",
        folder: "D3D12",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
        },
        members: &[
            Member {
                name: "D3D12Core.dll",
                in_archive: "build/native/bin/x64/D3D12Core.dll",
                sha256: "70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0",
            },
            Member {
                name: "LICENSE.txt",
                in_archive: "LICENSE.txt",
                sha256: "c30b054818f141f016901bbb6260069bed3bdb0ee30bbad52f389258ec1a50af",
            },
        ],
    },
    RuntimeSpec {
        id: "sdl",
        name: "SDL3 3.4.20",
        description: "창·컨트롤러 입력 처리 런타임 (SDL3.dll)",
        folder: "",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
        },
        members: &[
            Member {
                name: "SDL3.dll",
                in_archive: "SDL3.dll",
                sha256: "66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40",
            },
            Member {
                name: "sdl3-license.txt",
                in_archive: "LICENSE.txt",
                sha256: "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
            },
        ],
    },
    RuntimeSpec {
        id: "dlss",
        name: "NVIDIA DLSS 310.9.16",
        description: "GeForce RTX용 DLSS 업스케일링 런타임",
        folder: "dlss",
        optional: false,
        is_nr: false,
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member {
            name: "nvngx_dlss.dll",
            in_archive: "",
            sha256: "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        }],
    },
    RuntimeSpec {
        id: "dlss-rr",
        name: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        description: "RTX 반사·조명 레이 트레이싱 노이즈 제거 런타임",
        folder: "dlss",
        optional: false,
        is_nr: false,
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member {
            name: "nvngx_dlssd.dll",
            in_archive: "",
            sha256: "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        }],
    },
    RuntimeSpec {
        id: "dlss-latewarp",
        name: "NVIDIA Reflex 2 Frame Warp 310.7",
        description: "선택 항목 · RTX 카메라 지연 감소 (nvngx_latewarp.dll)",
        folder: "dlss",
        optional: true,
        is_nr: false,
        source: Source::Files {
            base: "https://github.com/skuza-oss/vodka-runtimes/releases/download/latewarp-310.7",
        },
        members: &[Member {
            name: "nvngx_latewarp.dll",
            in_archive: "",
            sha256: "4cd075c1602458f731480db39c8c84965fb15c36e77c5ecc3304a6c199a893d2",
        }],
    },
    RuntimeSpec {
        id: "dlss-nr",
        name: "DLSS 5 Neural Rendering 310.9.16 (RTX 50)",
        description: "실험적 · RTX 50 전용 NVIDIA 서명 버전 (~711 MB 다운로드)",
        folder: "dlss",
        optional: true,
        is_nr: true,
        source: Source::Archive {
            url: NR_ARCHIVE_URL,
            pin: Some(NR_ARCHIVE_PIN),
        },
        members: &[Member {
            name: "nvngx_dlssnr.dll",
            in_archive: "OptiScaler/streamline/nvngx_dlssnr.dll",
            sha256: "2bc19bc09a7b89dd44f73e2ac0108fcc586e2154bdd0830f242f4f040e28789f",
        }],
    },
    RuntimeSpec {
        id: "dlss-nr-compat",
        name: "DLSS 5 Neural Rendering 310.9.16 (RTX 20/30/40)",
        description: "실험적 · RTX 20/30/40용 openNR 호환 버전 (~711 MB 다운로드)",
        folder: "dlss-nr-compat",
        optional: true,
        is_nr: true,
        source: Source::Archive {
            url: NR_ARCHIVE_URL,
            pin: Some(NR_ARCHIVE_PIN),
        },
        members: &[Member {
            name: "nvngx_dlssnr.dll",
            in_archive: "nvngx_dlssnr.dll",
            sha256: "cdfa6c1ec784867182164c7836f324f087b5c9f374d0c9fe46f54999feabf3ed",
        }],
    },
    RuntimeSpec {
        id: "dlss-int8",
        name: "DLSS INT8 Accelerator 0.4.3-bugfix2",
        description: "RTX 20/30 시리즈용 INT8 가속 (version.dll → dlssg_sm86.dll 자동 배치)",
        folder: "dlss-int8",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            pin: Some("032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860"),
        },
        members: &[
            Member {
                name: "dlssg_sm86.dll",
                in_archive: "version.dll",
                sha256: "898190fe1521027cd6b3a2a881a2558a993be7dbf9c94ec90c6128e36f634a56",
            },
            Member {
                name: "dlssg_sm86/backend/sm86_backend.dll",
                in_archive: "dlssg_sm86/backend/sm86_backend.dll",
                sha256: "2e73ff16db16cf75bd9aecfdbe918520c112db4595572602bab0be311e472fdb",
            },
            Member {
                name: "dlssg_sm86/kernels/fg_kernels.dll",
                in_archive: "dlssg_sm86/kernels/fg_kernels.dll",
                sha256: "1b98a185873edefbfac0fbc2874b1da85289b84c963d340f87c7cc5e7eaff7b3",
            },
            Member {
                name: "dlssg_sm86/runtime/nvngx_dlssg.dll",
                in_archive: "dlssg_sm86/runtime/nvngx_dlssg.dll",
                sha256: "cadee1aa6db3907babdc3285da2aebc4553d92b89c38ba3eae8abd8bba1bea72",
            },
            Member {
                name: "dlssg_sm86/sr/nvngx_dlss.dll",
                in_archive: "dlssg_sm86/sr/nvngx_dlss.dll",
                sha256: "858ccff96360c3098db9264cd6f13d04a027e09b6ce7ad5bbc297570e824b4f2",
            },
            Member {
                name: "dlssg_sm86/sr/sr_kernels.dll",
                in_archive: "dlssg_sm86/sr/sr_kernels.dll",
                sha256: "da77fb2ee39137145545511b68a179c85942b32615ddc615dcc4807a9c48801c",
            },
            Member {
                name: "dlssg_sm86/rr/nvngx_dlssd.dll",
                in_archive: "dlssg_sm86/rr/nvngx_dlssd.dll",
                sha256: "8be37e0da7a04852a84e45315f7d231ca59a3c3c71f6b4ea9680e883966b3cbf",
            },
            Member {
                name: "dlssg_sm86/rr/rr_kernels.dll",
                in_archive: "dlssg_sm86/rr/rr_kernels.dll",
                sha256: "66450c1e516c8341323adb95eb4b872b8165ee6bec0edc0c7919368c94d4cc7a",
            },
            Member {
                name: "THIRD_PARTY_NOTICES.txt",
                in_archive: "THIRD_PARTY_NOTICES.txt",
                sha256: "4963071aad4988b4b2323a35eb36ae0fbb23faba3d50be03cf0d85313f5206b9",
            },
        ],
    },
    RuntimeSpec {
        id: "fsr",
        name: "AMD FidelityFX 2.4.0",
        description: "FSR 업스케일링 및 2× 프레임 생성 런타임 (loader/upscaler/fg)",
        folder: "fsr",
        optional: false,
        is_nr: false,
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[
            Member {
                name: "amd_fidelityfx_loader_dx12.dll",
                in_archive: "",
                sha256: "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            },
            Member {
                name: "amd_fidelityfx_upscaler_dx12.dll",
                in_archive: "",
                sha256: "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            },
            Member {
                name: "amd_fidelityfx_framegeneration_dx12.dll",
                in_archive: "",
                sha256: "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            },
        ],
    },
    RuntimeSpec {
        id: "xess",
        name: "Intel XeSS 3.0.2",
        description: "XeSS 업스케일링 및 프레임 생성 런타임",
        folder: "xess",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
        },
        members: &[
            Member {
                name: "libxess.dll",
                in_archive: "bin/libxess.dll",
                sha256: "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            },
            Member {
                name: "libxess_fg.dll",
                in_archive: "bin/libxess_fg.dll",
                sha256: "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            },
            Member {
                name: "libxell.dll",
                in_archive: "bin/libxell.dll",
                sha256: "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            },
            Member {
                name: "LICENSE.txt",
                in_archive: "LICENSE.txt",
                sha256: "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
            },
        ],
    },
    RuntimeSpec {
        id: "streamline",
        name: "NVIDIA Streamline 2.14.16",
        description: "DLSS 프레임 생성 및 NVIDIA Reflex 플러그인",
        folder: "streamline",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
        },
        members: &[
            Member {
                name: "sl.interposer.dll",
                in_archive: "bin/x64/sl.interposer.dll",
                sha256: "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            },
            Member {
                name: "sl.common.dll",
                in_archive: "bin/x64/sl.common.dll",
                sha256: "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            },
            Member {
                name: "sl.dlss_g.dll",
                in_archive: "bin/x64/sl.dlss_g.dll",
                sha256: "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            },
            Member {
                name: "sl.reflex.dll",
                in_archive: "bin/x64/sl.reflex.dll",
                sha256: "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            },
            Member {
                name: "sl.pcl.dll",
                in_archive: "bin/x64/sl.pcl.dll",
                sha256: "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            },
            Member {
                name: "nvngx_dlssg.dll",
                in_archive: "bin/x64/nvngx_dlssg.dll",
                sha256: "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            },
        ],
    },
    RuntimeSpec {
        id: "mfg",
        name: "Universal MFG-Unlocker 1.7.3",
        description: "RTX 20/30/40 멀티 프레임 생성 언로커 런타임",
        folder: "mfg",
        optional: false,
        is_nr: false,
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        },
        members: &[Member {
            name: "MFGUnlocker.dll",
            in_archive: "MFGUnlocker.dll",
            sha256: "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        }],
    },
];

fn spec_url(spec: &RuntimeSpec) -> String {
    match spec.source {
        Source::Archive { url, .. } => url.to_string(),
        Source::Files { base } => {
            if let Some(first) = spec.members.first() {
                format!("{base}/{}", first.name)
            } else {
                base.to_string()
            }
        }
    }
}

fn download_limit(spec: &RuntimeSpec) -> u64 {
    if spec.is_nr { NR_ARCHIVE_SIZE } else { MAX_DOWNLOAD }
}

fn member_limit(member: &Member) -> u64 {
    if member.name == "nvngx_dlssnr.dll" { NR_MAX_MEMBER } else { MAX_MEMBER }
}

fn sha256_hex(reader: impl Read, limit: u64) -> Result<String> {
    let mut hasher = Sha256::new();
    let bytes = io::copy(&mut reader.take(limit + 1), &mut hasher)?;
    ensure!(bytes <= limit, "파일이 허용 크기 한도를 초과했습니다.");
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_sha256(actual: &str, expected: &str, label: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 불일치 ({label}): 기대 {expected}, 실제 {actual}"
    );
    Ok(())
}

pub fn list_runtimes(vodka_dir: &Path) -> Vec<RuntimeItem> {
    RUNTIMES
        .iter()
        .map(|spec| {
            let (installed, file_count, size_bytes) = inspect_runtime(vodka_dir, spec);
            RuntimeItem {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                description: spec.description.to_string(),
                installed,
                optional: spec.optional,
                file_count,
                size_bytes,
                install_url: spec_url(spec),
            }
        })
        .collect()
}

pub fn install_runtime(vodka_dir: &Path, id: &str) -> Result<String> {
    let spec = RUNTIMES
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| anyhow!("알 수 없는 런타임 ID: {id}"))?;
    let target_dir = if spec.folder.is_empty() {
        vodka_dir.to_path_buf()
    } else {
        vodka_dir.join(spec.folder)
    };
    fs::create_dir_all(&target_dir)
        .with_context(|| format!("런타임 폴더 생성 실패: {}", target_dir.display()))?;

    let timeout_secs = if spec.is_nr { 900 } else { 300 };
    let client = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .context("HTTP 클라이언트 생성 실패")?;

    let mut installed_count = 0usize;
    match spec.source {
        Source::Files { base } => {
            for member in spec.members {
                let url = format!("{base}/{}", member.name);
                let mut staged = download_to_temp(&client, &url, &target_dir, download_limit(spec), member.name)?;
                let digest = sha256_hex(&mut *staged.as_file_mut(), member_limit(member))?;
                verify_sha256(&digest, member.sha256, member.name)?;
                staged.as_file_mut().seek(SeekFrom::Start(0))?;
                persist_member(&target_dir, member.name, staged)?;
                installed_count += 1;
            }
        }
        Source::Archive { url, pin } => {
            let mut archive_file = download_to_temp(&client, url, &target_dir, download_limit(spec), spec.name)?;
            if let Some(expected_pin) = pin {
                let digest = sha256_hex(&mut *archive_file.as_file_mut(), download_limit(spec))?;
                verify_sha256(&digest, expected_pin, spec.name)?;
                archive_file.as_file_mut().seek(SeekFrom::Start(0))?;
            }
            let mut archive = ZipArchive::new(archive_file.reopen()?)
                .context("다운로드한 런타임 아카이브가 올바른 ZIP이 아니에요.")?;
            for member in spec.members {
                let dest = target_dir.join(member.name);
                let parent = dest.parent().context("대상 상위 폴더를 찾을 수 없습니다.")?;
                fs::create_dir_all(parent)?;
                let mut entry = archive
                    .by_name(member.in_archive)
                    .with_context(|| format!("아카이브 내 필수 파일 누락: {}", member.in_archive))?;
                let mut staged = NamedTempFile::new_in(parent)
                    .with_context(|| format!("임시 파일 생성 실패: {}", parent.display()))?;
                let limit = member_limit(member);
                let written = io::copy(&mut (&mut entry).take(limit + 1), staged.as_file_mut())?;
                ensure!(written <= limit, "{} 파일이 크기 한도를 초과했습니다.", member.name);
                staged.as_file_mut().flush()?;
                staged.as_file_mut().seek(SeekFrom::Start(0))?;
                let digest = sha256_hex(&mut *staged.as_file_mut(), limit)?;
                verify_sha256(&digest, member.sha256, member.name)?;
                staged.as_file_mut().sync_all()?;
                staged.persist(&dest).map_err(|e| {
                    anyhow!("{} 교체 실패 (게임을 종료해 주세요): {}", dest.display(), e.error)
                })?;
                installed_count += 1;
            }
        }
    }

    if installed_count == 0 {
        bail!("{} 설치할 파일이 없습니다.", spec.name);
    }
    Ok(format!("{} 설치 완료 ({}개 파일, SHA-256 검증됨)", spec.name, installed_count))
}

fn inspect_runtime(vodka_dir: &Path, spec: &RuntimeSpec) -> (bool, usize, u64) {
    let dir = if spec.folder.is_empty() {
        vodka_dir.to_path_buf()
    } else {
        vodka_dir.join(spec.folder)
    };
    let mut found = 0usize;
    let mut total_size = 0u64;
    for member in spec.members {
        let path = dir.join(member.name);
        if path.is_file() {
            found += 1;
            total_size += fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        }
    }
    (found == spec.members.len(), found, total_size)
}

fn download_to_temp(
    client: &Client,
    url: &str,
    dir: &Path,
    limit: u64,
    label: &str,
) -> Result<NamedTempFile> {
    let resp = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .with_context(|| format!("{label} 다운로드 실패: {url}"))?;
    if let Some(len) = resp.content_length() {
        ensure!(len <= limit, "{label} 다운로드 크기가 허용 한도를 초과했습니다.");
    }
    let mut tmp = NamedTempFile::new_in(dir)
        .with_context(|| format!("임시 파일 생성 실패: {}", dir.display()))?;
    let written = io::copy(&mut resp.take(limit + 1), tmp.as_file_mut())
        .with_context(|| format!("{label} 저장 실패"))?;
    ensure!(written <= limit, "{label} 다운로드 크기가 허용 한도를 초과했습니다.");
    tmp.as_file_mut().flush()?;
    tmp.seek(SeekFrom::Start(0))?;
    Ok(tmp)
}

fn persist_member(target_dir: &Path, rel_name: &str, staged: NamedTempFile) -> Result<()> {
    let dest = target_dir.join(rel_name);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    staged.as_file().sync_all()?;
    staged.persist(&dest).map_err(|e| {
        anyhow!("{} 교체 실패 (게임을 종료해 주세요): {}", dest.display(), e.error)
    })?;
    Ok(())
}
