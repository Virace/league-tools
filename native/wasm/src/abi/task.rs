//! 只有访问文件和区间源的入口需要挂起请求，纯 WEM 判定不链接这些导出。
use super::{bytes, finish, set_output, Result};
use league_tools_core::source::Source;
use std::cell::RefCell;
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};
use std::thread::LocalKey;

type Task = Pin<Box<dyn Future<Output = Result>>>;
pub type Slots<T> = LocalKey<RefCell<Vec<Option<T>>>>;

thread_local! {
    static PENDING: RefCell<Vec<Option<Task>>> = const { RefCell::new(Vec::new()) };
}

pub fn insert<T>(slots: &'static Slots<T>, value: T) -> u32 {
    slots.with_borrow_mut(|slots| {
        if let Some(i) = slots.iter().position(Option::is_none) {
            slots[i] = Some(value);
            i as u32 + 1
        } else {
            slots.push(Some(value));
            slots.len() as u32
        }
    })
}

pub fn get<T>(slots: &'static Slots<T>, id: u32) -> Result<T>
where
    T: Clone,
{
    slots.with_borrow(|slots| item(slots, id).cloned())
}

pub fn item<T>(slots: &[Option<T>], id: u32) -> Result<&T> {
    slots
        .get(id.wrapping_sub(1) as usize)
        .and_then(Option::as_ref)
        .ok_or_else(|| "对象已关闭".to_string())
}

pub fn take<T>(slots: &'static Slots<T>, id: u32) -> Option<T> {
    slots.with_borrow_mut(|slots| slots.get_mut(id.wrapping_sub(1) as usize)?.take())
}

// 共享缓冲区只在同步 poll 期间使用。让出前已转移所有权，等待时允许嵌套任务。
fn step(mut task: Task) -> i32 {
    match task.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(out) => finish(out),
        Poll::Pending => insert(&PENDING, task) as i32,
    }
}

pub fn start(task: impl Future<Output = Result> + 'static) -> i32 {
    step(Box::pin(task))
}

#[no_mangle]
pub extern "C" fn resume(id: u32) -> i32 {
    match take(&PENDING, id) {
        Some(task) => step(task),
        None => finish(Err("请求已取消或结束".into())),
    }
}

#[no_mangle]
pub extern "C" fn cancel(id: u32) {
    take(&PENDING, id);
}

pub async fn request(data: Vec<u8>) -> Vec<u8> {
    let mut request = Some(data);
    poll_fn(move |_| {
        if let Some(data) = request.take() {
            set_output(data);
            Poll::Pending
        } else {
            Poll::Ready(bytes())
        }
    })
    .await
}

pub struct Host(pub u64);

impl Source for Host {
    fn size(&self) -> u64 {
        self.0
    }

    async fn read_at(&self, offset: u64, length: usize) -> Result {
        let mut query = vec![0];
        query.extend(offset.to_le_bytes());
        query.extend((length as u32).to_le_bytes());
        Ok(request(query).await)
    }
}
