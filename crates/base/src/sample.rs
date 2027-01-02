/// 메모리에 올린 소리. 만든 뒤에는 바뀌지 않는다
#[derive(Debug, PartialEq)]
pub struct Sample {
    pub rate: u32,
    /// 왼쪽과 오른쪽. 모노는 양쪽이 같다
    pub frames: Box<[[f32; 2]]>,
}
