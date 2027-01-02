# 리뷰 기준

`/code-review`를 직접 돌릴 때 쓰는 코드 기준이다. 방향이 맞는지는 정기 아키텍처 점검이 따로 본다.
폴더별 기준은 그 폴더의 `REVIEW.md`에 있고, 이 파일에 더해진다.

"(제안)"이 붙은 항목은 `docs/decisions.md`에서 아직 확정하지 않은 결정에 기댄 것이다. 어긋나면 막지 말고, 결정을 바꾸려는 것인지 물어라.

설계는 `docs/architecture.md`가 기준이다. 코드가 문서와 다르면 어느 쪽이 맞는지 물어라.

## 의존 규칙

`docs/architecture.md`의 의존 표가 기준이다. 특히 다음을 본다.

- `base`, `dsp`, `plugin/abi`는 워크스페이스의 다른 크레이트에 의존하지 않는다
- `engine`은 `ui`, `ai`, `platform`, `plugin/ipc`에 의존하지 않는다
- `plugin/vst3-host`는 `plugin/ipc`에 의존하지 않는다
- `plugins/*`는 `plugin/sdk`와 `dsp`만 쓴다
- `ui`와 `ai`는 `model`을 직접 바꾸지 않고 `command`를 거친다

`Cargo.toml`이 바뀐 PR은 이것부터 확인한다.

## 공통

- `unsafe` 블록마다 왜 안전한지 주석이 있는가
- 새 외부 크레이트를 들였다면 라이선스가 MIT, Apache-2.0, BSD 계열인가. GPL은 GPLv3와 합칠 수 있는 것만 들이고 `docs/decisions.md`에 이유가 있어야 한다. `plugin/abi`에는 들이지 않는다. MPL-2.0은 `media`에만 허용한다
- `plugin/abi`는 MIT다. GPL인 다른 크레이트의 코드를 옮겨 오지 않았는가. 타입과 상수만 있고 실행 코드가 없는가
- 다른 신스(Vital, Surge XT 등)의 코드를 옮겨 오지 않았는가. 계산하는 방법을 참고하는 것은 된다
- VST2 관련 코드나 헤더가 들어오지 않았는가
- 설계 결정을 바꿨으면 `docs/architecture.md`를 고치고 `docs/decisions.md`에 이유를 남겼는가

## 지적하지 않는 것

- 포맷과 이름 취향. `cargo fmt`와 `clippy`가 본다
- PR이 건드리지 않은 코드의 기존 문제
