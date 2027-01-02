# xtask

개발용 보조 도구이며 DAW 실행 바이너리에는 포함되지 않습니다.
명령은 `check-deps`와 `bundle` 두 가지입니다.
`check-deps`는 크레이트 사이의 의존 규칙을 검사하고, `bundle`은 내장 플러그인을 다른 DAW에서도 쓸 수 있는 `.clap` 파일로 만들어 `target/bundle`에 놓습니다.
