//! 플랫폼 계층: OS에 의존하는 코드(파일·스레드·시계·소켓·할당 집계)는 이 크레이트에만 둔다.

pub mod fs {
    //! 개발용 출력 파일 쓰기와 파일 읽기.

    use std::fs::{self, File};
    use std::io;
    use std::path::Path;

    /// 쓰기용 출력 파일 핸들.
    pub type OutputFile = File;

    fn ensure_parent(path: &Path) -> io::Result<()> {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => fs::create_dir_all(parent),
            _ => Ok(()),
        }
    }

    /// 부모 디렉터리를 만든 뒤 쓰기용 파일을 새로 만든다. 같은 이름의 파일은 덮어쓴다.
    ///
    /// # Errors
    /// 디렉터리나 파일을 만들 수 없으면 I/O 에러를 돌려준다.
    pub fn create_output_file(path: &Path) -> io::Result<OutputFile> {
        ensure_parent(path)?;
        File::create(path)
    }

    /// 디스크에 없다 (웹처럼 파일 시스템이 없는 것도).
    fn missing(e: &io::Error) -> bool {
        matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::Unsupported
        )
    }

    /// 텍스트 파일을 통째로 읽는다 (디스크에 없으면 마운트한 묶음에서).
    ///
    /// # Errors
    /// 파일을 읽을 수 없거나 UTF-8이 아니면 I/O 에러.
    pub fn read_text(path: &Path) -> io::Result<String> {
        match fs::read_to_string(path) {
            Err(e) if missing(&e) => {
                let bytes = crate::pack::read(path).ok_or(e)?;
                String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
            other => other,
        }
    }

    /// 바이너리 파일을 통째로 읽는다 (디스크에 없으면 마운트한 묶음에서).
    ///
    /// # Errors
    /// 파일을 읽을 수 없으면 I/O 에러.
    pub fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
        match fs::read(path) {
            Err(e) if missing(&e) => crate::pack::read(path).ok_or(e),
            other => other,
        }
    }

    /// 파일 크기와 수정 시각. 없으면 `None`.
    #[must_use]
    pub fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
        let meta = fs::metadata(path).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    }

    /// 폴더가 있는지 (마운트한 묶음의 뿌리도).
    #[must_use]
    pub fn is_dir(path: &Path) -> bool {
        path.is_dir() || crate::pack::is_root(path)
    }

    /// 실행 파일이 있는 폴더.
    #[must_use]
    pub fn exe_dir() -> Option<std::path::PathBuf> {
        std::env::current_exe()
            .ok()?
            .parent()
            .map(Path::to_path_buf)
    }

    /// 파일이 있는지 (마운트한 묶음 안도).
    #[must_use]
    pub fn exists(path: &Path) -> bool {
        path.is_file() || crate::pack::contains(path)
    }

    /// `root` 아래의 모든 파일 (하위 폴더 포함, 경로순). 숨김 폴더(`.`로 시작)는 건너뛴다.
    ///
    /// # Errors
    /// `root`를 읽을 수 없으면 I/O 에러.
    pub fn list_files(root: &Path) -> io::Result<Vec<std::path::PathBuf>> {
        if !root.is_dir()
            && let Some(files) = crate::pack::list(root)
        {
            return Ok(files);
        }
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir)? {
                let path = entry?.path();
                let hidden = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                if hidden {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// 파일을 옮긴다 (부모 디렉터리는 만든다).
    ///
    /// # Errors
    /// 옮길 수 없으면 I/O 에러.
    pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
        ensure_parent(to)?;
        fs::rename(from, to)
    }

    /// 파일을 지운다. 없으면 아무것도 하지 않는다.
    ///
    /// # Errors
    /// 있는데 지울 수 없으면 I/O 에러.
    pub fn remove_file(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// 파일을 복사한다 (부모 디렉터리는 만들고, 실행 권한을 유지한다).
    ///
    /// # Errors
    /// 원본을 읽거나 대상을 쓸 수 없으면 I/O 에러.
    pub fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
        ensure_parent(to)?;
        fs::copy(from, to).map(|_| ())
    }

    /// 부모 디렉터리를 만든 뒤 바이트를 파일에 통째로 쓴다.
    ///
    /// # Errors
    /// 디렉터리를 만들거나 파일을 쓸 수 없으면 I/O 에러를 돌려준다.
    pub fn write_output_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
        ensure_parent(path)?;
        fs::write(path, bytes)
    }
}

pub mod host;
pub mod jobs;

pub mod pack {
    //! 에셋 묶음 파일(`*.pak`): 폴더 하나를 파일 하나로. 마운트하면 `fs` 읽기가 디스크에 없는 파일을 여기서 찾는다.
    //!
    //! 형식: `RPAK1\n`, 색인 줄 수, 줄마다 `경로\t시작\t길이`, 그 뒤 내용을 이어 붙임.

    use std::collections::BTreeMap;
    use std::fmt::Write as _;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, OnceLock, PoisonError, RwLock};

    const MAGIC: &str = "RPAK1";

    struct Mounted {
        root: PathBuf,
        data: Arc<Vec<u8>>,
        entries: BTreeMap<String, (usize, usize)>,
    }

    fn mounts() -> &'static RwLock<Vec<Mounted>> {
        static MOUNTS: OnceLock<RwLock<Vec<Mounted>>> = OnceLock::new();
        MOUNTS.get_or_init(|| RwLock::new(Vec::new()))
    }

    fn key(path: &Path) -> String {
        path.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }

    /// 폴더 `dir`의 모든 파일(숨김 폴더 제외)을 묶음 바이트로 만든다. (파일 수, 바이트).
    ///
    /// # Errors
    /// 폴더나 파일을 읽을 수 없으면.
    pub fn build(dir: &Path) -> io::Result<(usize, Vec<u8>)> {
        let files = crate::fs::list_files(dir)?;
        let mut index = String::new();
        let mut body = Vec::new();
        for file in &files {
            let bytes = std::fs::read(file)?;
            let relative = file.strip_prefix(dir).unwrap_or(file);
            let _ = writeln!(index, "{}\t{}\t{}", key(relative), body.len(), bytes.len());
            body.extend_from_slice(&bytes);
        }
        let mut out = format!("{MAGIC}\n{}\n", files.len()).into_bytes();
        out.extend_from_slice(index.as_bytes());
        out.extend_from_slice(&body);
        Ok((files.len(), out))
    }

    /// 묶음 파일을 읽어 `root`(가상 폴더)에 붙인다. 붙인 파일 수.
    ///
    /// # Errors
    /// 파일을 읽을 수 없거나 형식이 맞지 않으면.
    pub fn mount(pack: &Path, root: &Path) -> io::Result<usize> {
        let bytes = std::fs::read(pack)?;
        mount_bytes(&bytes, root, &pack.display().to_string())
    }

    /// 묶음 바이트(웹에서 내려받은 것 등)를 `root`에 붙인다. `name`은 오류 메시지용. 붙인 파일 수.
    ///
    /// # Errors
    /// 형식이 맞지 않으면.
    pub fn mount_bytes(bytes: &[u8], root: &Path, name: &str) -> io::Result<usize> {
        let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {why}"));
        let mut lines = 0usize;
        let mut cursor = 0usize;
        let next_line = |cursor: &mut usize| -> Option<String> {
            let rest = bytes.get(*cursor..)?;
            let end = rest.iter().position(|b| *b == b'\n')?;
            let line = String::from_utf8_lossy(&rest[..end]).into_owned();
            *cursor += end + 1;
            Some(line)
        };
        if next_line(&mut cursor).as_deref() != Some(MAGIC) {
            return Err(bad("묶음 형식이 아닙니다"));
        }
        let count: usize = next_line(&mut cursor)
            .and_then(|l| l.parse().ok())
            .ok_or_else(|| bad("파일 수가 없습니다"))?;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let line = next_line(&mut cursor).ok_or_else(|| bad("색인이 잘렸습니다"))?;
            let mut parts = line.split('\t');
            let (Some(path), Some(start), Some(len)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(bad("색인 줄 형식"));
            };
            let start: usize = start.parse().map_err(|_| bad("시작 위치"))?;
            let len: usize = len.parse().map_err(|_| bad("길이"))?;
            entries.insert(path.to_owned(), (start, len));
            lines += 1;
        }
        let body = bytes[cursor..].to_vec();
        if entries.values().any(|(s, l)| s + l > body.len()) {
            return Err(bad("내용이 잘렸습니다"));
        }
        let mut all = mounts().write().unwrap_or_else(PoisonError::into_inner);
        all.retain(|m| m.root != root);
        all.push(Mounted {
            root: root.to_path_buf(),
            data: Arc::new(body),
            entries,
        });
        Ok(lines)
    }

    fn find<T>(path: &Path, f: impl Fn(&Mounted, &str) -> Option<T>) -> Option<T> {
        let all = mounts().read().unwrap_or_else(PoisonError::into_inner);
        all.iter().find_map(|m| {
            let relative = path.strip_prefix(&m.root).ok()?;
            f(m, &key(relative))
        })
    }

    /// `path`가 마운트한 묶음 안인가 (묶음은 읽기 전용).
    #[must_use]
    pub fn is_packed(path: &Path) -> bool {
        find(path, |_, _| Some(())).is_some()
    }

    /// 마운트한 묶음에서 파일을 읽는다.
    #[must_use]
    pub fn read(path: &Path) -> Option<Vec<u8>> {
        find(path, |m, k| {
            m.entries
                .get(k)
                .and_then(|&(s, l)| m.data.get(s..s + l).map(<[u8]>::to_vec))
        })
    }

    /// 마운트한 묶음에 파일이 있는지.
    #[must_use]
    pub fn contains(path: &Path) -> bool {
        find(path, |m, k| m.entries.contains_key(k).then_some(())).is_some()
    }

    /// `path`가 마운트한 묶음의 뿌리인지.
    #[must_use]
    pub fn is_root(path: &Path) -> bool {
        mounts()
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|m| m.root == path)
    }

    /// 마운트한 묶음의 파일 목록 (`root`가 묶음 뿌리일 때).
    #[must_use]
    pub fn list(root: &Path) -> Option<Vec<PathBuf>> {
        let all = mounts().read().unwrap_or_else(PoisonError::into_inner);
        let m = all.iter().find(|m| m.root == root)?;
        Some(m.entries.keys().map(|k| m.root.join(k)).collect())
    }

    #[cfg(test)]
    mod tests {
        use std::path::Path;

        #[test]
        fn mounted_bytes_are_read_through_fs_like_files() {
            let bytes = b"RPAK1
2
scenes/a.txt	0	5
b.bin	5	3
helloxyz";
            let root = Path::new("web-mount-test");
            assert_eq!(super::mount_bytes(bytes, root, "t.pak").ok(), Some(2));
            assert_eq!(
                crate::fs::read_text(&root.join("scenes/a.txt"))
                    .ok()
                    .as_deref(),
                Some("hello")
            );
            assert_eq!(
                crate::fs::read_bytes(&root.join("b.bin")).ok(),
                Some(b"xyz".to_vec())
            );
            assert!(crate::fs::is_dir(root));
            assert!(
                super::mount_bytes(
                    b"NOPE
", root, "t.pak"
                )
                .is_err(),
                "형식 거부"
            );
        }
    }
}

pub mod thread {
    //! 이름 붙은 스레드 생성.

    use std::io;

    /// 이름 붙은 백그라운드 스레드를 띄운다.
    ///
    /// # Errors
    /// OS가 스레드를 만들지 못하면 I/O 에러.
    pub fn spawn_named<F>(name: &str, body: F) -> io::Result<()>
    where
        F: FnOnce() + Send + 'static,
    {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (name, body);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "웹(wasm)에서는 스레드를 만들 수 없습니다",
            ))
        }
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)
            .map(drop)
    }

    pub use bound::ThreadBound;

    #[expect(
        unsafe_code,
        reason = "만든 스레드에서만 값을 꺼내게 검사하므로 Send가 아닌 값을 리소스에 담아도 안전하다"
    )]
    mod bound {
        use std::mem::ManuallyDrop;
        use std::thread::{self, ThreadId};

        /// 만든 스레드에서만 꺼낼 수 있는 값 (macOS `AppKit` 객체처럼 `Send`가 아닌 창 상태용).
        pub struct ThreadBound<T> {
            owner: ThreadId,
            value: ManuallyDrop<T>,
        }

        impl<T> ThreadBound<T> {
            /// 지금 스레드에 묶는다.
            pub fn new(value: T) -> Self {
                Self {
                    owner: thread::current().id(),
                    value: ManuallyDrop::new(value),
                }
            }

            /// 만든 스레드면 값, 다른 스레드면 `None`.
            pub fn get_mut(&mut self) -> Option<&mut T> {
                (thread::current().id() == self.owner).then_some(&mut *self.value)
            }
        }

        impl<T> Drop for ThreadBound<T> {
            fn drop(&mut self) {
                if thread::current().id() == self.owner {
                    // SAFETY: 한 번만 drop되고 이후 value는 쓰이지 않는다.
                    unsafe { ManuallyDrop::drop(&mut self.value) };
                }
            }
        }

        // SAFETY: 값에는 `get_mut`(만든 스레드 검사)과 만든 스레드의 drop으로만 닿는다.
        // 다른 스레드의 drop은 값을 해제하지 않고 버린다.
        unsafe impl<T> Send for ThreadBound<T> {}
        // SAFETY: `&self`로는 값에 닿을 수 없다.
        unsafe impl<T> Sync for ThreadBound<T> {}
    }

    #[cfg(test)]
    mod tests {
        use std::rc::Rc;

        use super::ThreadBound;

        #[test]
        fn value_is_reachable_only_from_owner_thread_and_not_dropped_elsewhere() {
            let shared = Rc::new(1);
            let mut bound = ThreadBound::new(Rc::clone(&shared));
            assert_eq!(bound.get_mut().map(|v| **v), Some(1));
            let mut other = std::thread::spawn(move || {
                let reached = bound.get_mut().is_some();
                (reached, bound)
            })
            .join()
            .unwrap_or_else(|_| unreachable!());
            assert!(!other.0);
            assert!(other.1.get_mut().is_some());
            let leaked = ThreadBound::new(Rc::clone(&shared));
            std::thread::spawn(move || drop(leaked))
                .join()
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(Rc::strong_count(&shared), 3);
        }
    }
}

pub mod alloc {
    //! 힙 할당 집계 (`alloc-stats` 기능이 있을 때만).

    /// 시작 후 누적 힙 할당 통계.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct AllocStats {
        /// 지금 살아 있는 바이트.
        pub live_bytes: u64,
        /// 살아 있는 바이트의 최댓값.
        pub peak_bytes: u64,
        /// 누적 할당 횟수 (재할당 포함).
        pub allocations: u64,
        /// 누적 해제 횟수.
        pub deallocations: u64,
    }

    /// 이 스레드의 누적 힙 할당 횟수. 집계 기능이 없으면 `None`.
    #[must_use]
    pub fn thread_allocations() -> Option<u64> {
        #[cfg(feature = "alloc-stats")]
        {
            Some(counting::thread_allocations())
        }
        #[cfg(not(feature = "alloc-stats"))]
        {
            None
        }
    }

    /// 현재 통계. 이 빌드에 집계 기능이 없으면 `None`.
    #[must_use]
    pub fn stats() -> Option<AllocStats> {
        #[cfg(feature = "alloc-stats")]
        {
            Some(counting::snapshot())
        }
        #[cfg(not(feature = "alloc-stats"))]
        {
            None
        }
    }

    #[cfg(feature = "alloc-stats")]
    #[expect(
        unsafe_code,
        reason = "GlobalAlloc 구현은 unsafe 트레이트다. 실제 할당은 System에 그대로 넘긴다"
    )]
    mod counting {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;
        use std::sync::atomic::{AtomicU64, Ordering};

        use super::AllocStats;

        static LIVE: AtomicU64 = AtomicU64::new(0);
        static PEAK: AtomicU64 = AtomicU64::new(0);
        static ALLOCS: AtomicU64 = AtomicU64::new(0);
        static FREES: AtomicU64 = AtomicU64::new(0);

        thread_local! {
            // const 초기화라 할당자 안에서 써도 할당하지 않는다.
            static THREAD_ALLOCS: Cell<u64> = const { Cell::new(0) };
        }

        struct Counting;

        #[global_allocator]
        static GLOBAL: Counting = Counting;

        fn added(size: usize) {
            let size = size as u64;
            let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
            PEAK.fetch_max(live, Ordering::Relaxed);
            ALLOCS.fetch_add(1, Ordering::Relaxed);
            // 스레드 종료 중이면 셀이 이미 없을 수 있다.
            let _ = THREAD_ALLOCS.try_with(|c| c.set(c.get() + 1));
        }

        pub fn thread_allocations() -> u64 {
            THREAD_ALLOCS.try_with(Cell::get).unwrap_or(0)
        }

        fn removed(size: usize) {
            LIVE.fetch_sub(size as u64, Ordering::Relaxed);
            FREES.fetch_add(1, Ordering::Relaxed);
        }

        // SAFETY: `System`에 그대로 전달하고 계수는 원자 연산이라 할당자 계약이 바뀌지 않는다.
        unsafe impl GlobalAlloc for Counting {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                // SAFETY: 호출자의 계약을 그대로 전달한다.
                let ptr = unsafe { System.alloc(layout) };
                if !ptr.is_null() {
                    added(layout.size());
                }
                ptr
            }

            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                // SAFETY: ptr은 System이 같은 layout으로 준 것이다.
                unsafe { System.dealloc(ptr, layout) };
                removed(layout.size());
            }

            unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
                // SAFETY: alloc과 같다.
                let ptr = unsafe { System.alloc_zeroed(layout) };
                if !ptr.is_null() {
                    added(layout.size());
                }
                ptr
            }

            unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
                // SAFETY: ptr·layout은 이 할당자가 준 것이다.
                let new = unsafe { System.realloc(ptr, layout, new_size) };
                if !new.is_null() {
                    removed(layout.size());
                    added(new_size);
                }
                new
            }
        }

        pub fn snapshot() -> AllocStats {
            AllocStats {
                live_bytes: LIVE.load(Ordering::Relaxed),
                peak_bytes: PEAK.load(Ordering::Relaxed),
                allocations: ALLOCS.load(Ordering::Relaxed),
                deallocations: FREES.load(Ordering::Relaxed),
            }
        }
    }
}

pub mod fonts {
    //! OS 글꼴 찾기 (egui 기본 글꼴에 한글이 없다).

    use std::path::Path;

    /// 한중일 글꼴 파일 후보 (먼저 있는 것을 쓴다).
    #[cfg(target_os = "windows")]
    const CJK_FONTS: &[&str] = &["C:/Windows/Fonts/malgun.ttf", "C:/Windows/Fonts/gulim.ttc"];
    /// 한중일 글꼴 파일 후보 (먼저 있는 것을 쓴다).
    #[cfg(target_os = "macos")]
    const CJK_FONTS: &[&str] = &[
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
    ];
    /// 한중일 글꼴 파일 후보 (먼저 있는 것을 쓴다).
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const CJK_FONTS: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
    ];

    /// 한글이 들어 있는 시스템 글꼴의 (경로, 바이트). 찾지 못하면 `None`.
    #[must_use]
    pub fn system_cjk_font() -> Option<(&'static str, Vec<u8>)> {
        CJK_FONTS.iter().find_map(|path| {
            std::fs::read(Path::new(path))
                .ok()
                .map(|bytes| (*path, bytes))
        })
    }
}

/// 핫패치(라이브 코딩 1단) 저수준 도구.
pub mod hotpatch {
    /// 크기 0이고 drop이 없는 값(함수 아이템 등)의 복사본. 그 밖의 타입은 `None`.
    #[must_use]
    #[expect(
        unsafe_code,
        reason = "크기 0 타입의 값 복사 — 읽을 바이트가 없어 ptr::read가 항상 같은 값을 만든다"
    )]
    pub fn zst_copy<T>(value: &T) -> Option<T> {
        if size_of::<T>() == 0 && !std::mem::needs_drop::<T>() {
            // SAFETY: T는 크기 0이고 drop이 없어 복사해도 이중 해제가 없다.
            Some(unsafe { std::ptr::read(value) })
        } else {
            None
        }
    }

    /// dx 개발 서버가 보낸 패치(점프 테이블)를 적용한다. **프레임 경계에서만** 부른다.
    ///
    /// # Errors
    /// subsecond가 패치 라이브러리를 열 수 없으면 원인.
    #[cfg(feature = "hotpatch")]
    #[expect(
        unsafe_code,
        reason = "실행 중인 프로세스의 함수 표를 바꾼다 — subsecond의 unsafe API"
    )]
    pub fn apply(table: subsecond::JumpTable) -> Result<(), PatchError> {
        // SAFETY: dx가 이 프로세스용으로 링크한 테이블이고, 프레임 경계라 대상 함수가 실행 중이 아니다.
        unsafe { subsecond::apply_patch(table) }.map_err(|e| PatchError(format!("{e:?}")))
    }

    /// 패치를 적용하지 못한 까닭 (subsecond가 알려 준 원인).
    #[cfg(feature = "hotpatch")]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PatchError(String);

    #[cfg(feature = "hotpatch")]
    impl std::fmt::Display for PatchError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    #[cfg(feature = "hotpatch")]
    impl std::error::Error for PatchError {}
}

pub mod task {
    //! 비동기 작업 하나 (GPU 장치 요청 등): 데스크톱은 그 자리에서 끝까지 기다리고, 웹은 브라우저에 맡겨 나중에 결과가 온다.

    use std::future::Future;
    use std::sync::{Arc, Mutex, PoisonError};

    /// 결과를 기다리는 자리.
    #[derive(Debug)]
    pub struct Pending<T>(Arc<Mutex<Option<T>>>);

    impl<T> Pending<T> {
        /// 결과가 왔으면 꺼낸다.
        pub fn take(&self) -> Option<T> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
        }
    }

    /// 작업을 시작한다.
    pub fn run<F>(future: F) -> Pending<F::Output>
    where
        F: Future + 'static,
        F::Output: 'static,
    {
        let slot = Arc::new(Mutex::new(None));
        #[cfg(not(target_arch = "wasm32"))]
        {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(pollster::block_on(future));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let fill = Arc::clone(&slot);
            wasm_bindgen_futures::spawn_local(async move {
                let out = future.await;
                *fill.lock().unwrap_or_else(PoisonError::into_inner) = Some(out);
            });
        }
        Pending(slot)
    }
}

pub mod console {
    //! 콘솔 출력: 데스크톱은 stderr, 웹은 브라우저 개발자 도구 콘솔 (줄 단위).

    use std::io::{self, Write};

    /// 콘솔 쓰기.
    #[derive(Debug, Default)]
    pub struct Console {
        line: Vec<u8>,
    }

    /// 새 콘솔 쓰기 (`tracing` 작성기로 쓴다).
    #[must_use]
    pub fn writer() -> Console {
        Console::default()
    }

    /// 색을 쓸 수 있는 터미널인지.
    #[must_use]
    pub fn is_terminal() -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::io::IsTerminal;
            io::stderr().is_terminal()
        }
        #[cfg(target_arch = "wasm32")]
        false
    }

    fn emit(line: &[u8]) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = io::stderr().write_all(line);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let text = String::from_utf8_lossy(line);
            web_sys::console::log_1(&wasm_bindgen::JsValue::from_str(text.trim_end()));
        }
    }

    impl Write for Console {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.line.extend_from_slice(buf);
            while let Some(end) = self.line.iter().position(|b| *b == b'\n') {
                let rest = self.line.split_off(end + 1);
                emit(&self.line);
                self.line = rest;
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            if !self.line.is_empty() {
                emit(&std::mem::take(&mut self.line));
            }
            Ok(())
        }
    }

    impl Drop for Console {
        fn drop(&mut self) {
            let _ = self.flush();
        }
    }
}

pub mod time {
    //! 시각 타입 (웹에서는 브라우저 시계). 다른 크레이트는 `std::time::Instant` 대신 이것을 쓴다.

    #[cfg(not(target_arch = "wasm32"))]
    pub use std::time::{Instant, SystemTime, UNIX_EPOCH};
    #[cfg(target_arch = "wasm32")]
    pub use web_time::{Instant, SystemTime, UNIX_EPOCH};
}

pub mod clock {
    //! 진단용 벽시계 시각 (시뮬레이션은 `Time` 리소스를 쓴다).

    use crate::time::{SystemTime, UNIX_EPOCH};

    /// 유닉스 시각(밀리초). 시스템 시계가 1970년 이전이면 0.
    #[must_use]
    pub fn unix_millis() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    }

    /// 유닉스 시각.
    #[must_use]
    pub fn unix_time() -> std::time::Duration {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
    }
}

pub mod net {
    //! 논블로킹 UDP 소켓.

    use std::io;
    use std::net::{SocketAddr, UdpSocket};

    /// 한 패킷의 최대 크기 (netcode 1400바이트 + 여유).
    pub const MAX_DATAGRAM: usize = 1500;

    /// 논블로킹 UDP 소켓.
    #[derive(Debug)]
    pub struct Udp {
        socket: UdpSocket,
    }

    impl Udp {
        /// 주소에 묶는다 (`"0.0.0.0:5000"`, 포트 0 = 자동).
        ///
        /// # Errors
        /// 주소를 쓸 수 없으면 (이미 사용 중 등).
        pub fn bind(addr: SocketAddr) -> io::Result<Self> {
            let socket = UdpSocket::bind(addr)?;
            socket.set_nonblocking(true)?;
            Ok(Self { socket })
        }

        /// 실제로 묶인 주소 (포트 0으로 묶었을 때 배정된 포트 확인).
        ///
        /// # Errors
        /// OS가 주소를 알려 주지 못하면.
        pub fn local_addr(&self) -> io::Result<SocketAddr> {
            self.socket.local_addr()
        }

        /// 보낸다 (실패는 잃은 패킷으로 본다).
        ///
        /// # Errors
        /// OS가 보내기를 거부하면.
        pub fn send_to(&self, bytes: &[u8], to: SocketAddr) -> io::Result<()> {
            self.socket.send_to(bytes, to).map(|_| ())
        }

        /// 도착한 패킷 하나 (없으면 `None`). Windows의 `ConnectionReset`은 건너뛴다.
        pub fn recv_from(&self, buffer: &mut [u8]) -> Option<(usize, SocketAddr)> {
            loop {
                match self.socket.recv_from(buffer) {
                    Ok(received) => return Some(received),
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
                    Err(_) => return None,
                }
            }
        }
    }
}
