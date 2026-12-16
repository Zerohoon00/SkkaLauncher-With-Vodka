# SkkaLauncher With Vodka (SLVK)

VODKA 환경에서 **Menyoo DX12 (한글 유지) · OptiScaler · MFG Unlocker** 설치부터 그래픽 설정, 모드 관리, 오류 진단, 세이브 스냅샷 백업까지 한 번에 처리하는 Tauri v2 데스크톱 런처입니다.

## VODKA 기본 런처 대비 장점

| 영역 | VODKA 기본 런처 | SkkaLauncher With Vodka (SLVK) |
| --- | --- | --- |
| **모드/애드온 설치** | 수동으로 DLL·플러그인 배치 필요 | **원클릭 통합 설치** 및 개별 설치·재설치·켜기/끄기 지원 |
| **Menyoo 한글 유지** | 업데이트 시 덮어쓰기 위험 | `ko-KR.json`·`language = ko-KR` 자동 보호 + **한글 번역 단독 업데이트** (Google Drive/직링크/로컬) |
| **커스텀 모드 관리** | 직접 파일 관리 | **GitHub URL 자동 설치·업데이트·제거**, 사용자 메모 편집, `vodka-0.7.0` **네이티브 모드(`mods\` + ViceHook)** 자동 감지 |
| **그래픽 설정** | 기본/고급 분산, 동시 실행 시 충돌 가능 | **런처 옵션 + 인게임(`settings.ini`) + 실험적 그래픽(`[untested]`)** 4탭 통합, 카테고리 분류, **주황 점 변경 표시 + 개별 `↩` 복원 + 전체 초기화**, **슬라이더 직접 입력(범위 검증)**, **프리셋 JSON 공유**, `vodka-launcher.exe` 실행 중 저장 잠금 |
| **오류 대응 & 캐시** | 수동 로그 확인 | **오류 진단기 + 원클릭 자동 복구 + 순정 안전 모드 실행**, **익명화 진단 번들 ZIP(`%USERNAME%` 마스킹)**, **셰이더/파이프라인 캐시 백업·선별 비우기** |
| **세이브 보호** | 수동 복사 | 내보내기/복원 ZIP, **`vodka.exe` 종료 시 자동 스냅샷 백업**, **핀(Pin) 고정·메모·원클릭 롤백** |
| **UI/UX** | 기본 창 프레임 | 프레임리스 커스텀 타이틀바, 접이식 사이드바, 라이트/다크/자동 테마, 시스템 트레이 최소화 선택 |

## 빌드 방법

```bash
# 프론트엔드 의존성 설치 및 빌드
npm install
npm run build

# Tauri 릴리스 빌드
cd src-tauri
cargo build --release
```

배포 시에는 빌드된 실행 파일과 같은 폴더에 `packages/`(`menyoo/`, `optiscaler_mfg/`, `manifest.json`)를 함께 배치하면 됩니다.
