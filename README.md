# Tunedora (튠도라)

Rust로 처음부터 만들고 있는 DAW입니다. 별도의 오디오 프레임워크를 쓰지 않고 직접 구현하며, Windows부터 만듭니다.

설계를 마치고 뼈대만 잡아 둔 단계입니다. 아직 소리가 나지 않으며, 실제로 쓸 수 있는 프로그램이 아닙니다.

## 구조와 방향

- 곡 구성은 FL Studio처럼 패턴, 채널 랙, 플레이리스트, 믹서로 나눕니다.
- 외부 플러그인은 하나마다 별도 프로세스에서 돌립니다. 플러그인이 죽어도 곡은 살아 있게 하려는 구조입니다.
- 플러그인 규격은 CLAP에 AI용 확장을 더한 형태입니다. 기존 VST3는 어댑터로 연결하며, VST2는 지원하지 않습니다.
- AI는 곡을 바로 고치지 않고 변경만 제안합니다. AI를 꺼 두어도 모든 기능을 그대로 쓸 수 있게 만듭니다.

## 저장소 구성

- `apps/`: 실행 파일이 들어 있습니다.
- `crates/`: DAW를 이루는 라이브러리를 모아 두었습니다.
- `plugins/`: 내장 플러그인 6종이 들어 있습니다.
- `docs/`: 설계 문서를 모아 두었습니다.
- `tests/`: 통합 테스트를 둡니다.
- `xtask/`: 개발 도구를 둡니다.

플러그인 템플릿은 별도 저장소([tunedora/plugin-template](https://github.com/tunedora/plugin-template))에 있습니다.

## 문서

- [docs/architecture.md](docs/architecture.md): 전체 구조를 설명합니다. 여기부터 읽으시면 됩니다.
- [docs/direction.md](docs/direction.md): 지금 단계와 다음 단계를 정리했습니다.
- [docs/decisions.md](docs/decisions.md): 무엇을 왜 정했는지 기록했습니다.
- [docs/specs/core-architecture.md](docs/specs/core-architecture.md): 핵심 구조의 상세 명세입니다.

## 개발

빌드하려면 Rust와 Visual Studio 빌드 도구가 필요합니다.

```sh
cargo build
cargo test
cargo xtask check-deps
```

`cargo xtask check-deps`는 크레이트 사이의 의존 규칙을 검사합니다.

## 라이선스

라이선스는 아직 정하지 않았습니다. 외부 기여를 받기 전에 정합니다.
