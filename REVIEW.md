# 리뷰 기준

모든 PR에 적용한다. 폴더별 기준은 그 폴더의 `REVIEW.md`에 있고, 이 파일에 더해진다.
설계는 `docs/architecture.md`가 기준이다. 코드가 문서와 다르면 어느 쪽이 맞는지 물어라.

## 의존 규칙

- `base`, `dsp`, `plugin/abi`는 워크스페이스의 다른 크레이트에 의존하지 않는다
- `engine`은 `ui`와 `ai`에 의존하지 않는다
- `plugins/*`는 `plugin/sdk`와 `dsp`만 쓴다
- `ui`와 `ai`는 `model`을 직접 바꾸지 않고 `command`를 거친다

`Cargo.toml`이 바뀐 PR은 이 네 가지를 먼저 확인한다.

## 공통

- `unsafe` 블록마다 왜 안전한지 주석이 있는가
- 새 외부 크레이트를 들였다면 라이선스가 MIT, Apache-2.0, BSD 계열인가. GPL은 막는다
- VST2 관련 코드나 헤더가 들어오지 않았는가
- 설계 결정을 바꾼 PR이면 `docs/architecture.md`도 같이 고쳤는가

## 지적하지 않는 것

- 포맷과 이름 취향. `cargo fmt`와 `clippy`가 본다
- PR이 건드리지 않은 코드의 기존 문제
