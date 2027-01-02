use tunedora_base::rt::{CheckedAlloc, RtScope, violations};

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

#[test]
fn counts_only_inside_the_scope() {
    let before = violations();
    drop(vec![1, 2, 3]);
    assert_eq!(violations(), before);

    let scope = RtScope::enter();
    drop(std::hint::black_box(vec![1, 2, 3]));
    drop(scope);
    assert_eq!(violations(), before + 2);

    drop(vec![1, 2, 3]);
    assert_eq!(violations(), before + 2);
}
