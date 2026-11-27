//! 플랫폼 계층: OS에 의존하는 코드는 이 크레이트에만 둔다.
//!
//! UE 대응: HAL (`FPlatformMisc`, `FPlatformFileManager`). 다른 엔진 크레이트는
//! `std::fs`, `#[cfg(target_os = ...)]`, `std::thread::spawn`을 직접 쓰지 않고 이 크레이트를
//! 거친다 (코딩 표준 §10, `cargo xtask check`의 정책 검사가 강제).

pub mod fs {
    //! 개발용 출력 파일(로그, 크래시 리포트) 쓰기.
    //!
    //! 에셋 읽기는 여기가 아니라 M4의 `AssetReader`가 담당한다 (웹·모바일은 동기 파일 I/O가 없음).

    use std::fs::{self, File};
    use std::io;
    use std::path::Path;

    /// 쓰기용 출력 파일 핸들. 다른 크레이트는 `std::fs::File` 대신 이 이름을 쓴다.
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

    /// 텍스트 파일을 통째로 읽는다.
    /// (임시: M4부터 에셋은 비동기 `AssetReader`로 읽는다. 웹·Android에는 동기 파일 읽기가 없다.)
    ///
    /// # Errors
    /// 파일을 읽을 수 없거나 UTF-8이 아니면 I/O 에러.
    pub fn read_text(path: &Path) -> io::Result<String> {
        fs::read_to_string(path)
    }

    /// 바이너리 파일을 통째로 읽는다 (임시: M4부터 에셋은 `AssetReader`).
    ///
    /// # Errors
    /// 파일을 읽을 수 없으면 I/O 에러.
    pub fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    /// 파일 크기와 수정 시각 (핫 리로드·임포트 캐시가 "바뀌었는지" 판단). 없으면 `None`.
    #[must_use]
    pub fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
        let meta = fs::metadata(path).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    }

    /// 파일이 있는지.
    #[must_use]
    pub fn exists(path: &Path) -> bool {
        path.is_file()
    }

    /// `root` 아래의 모든 파일 (하위 폴더 포함, 경로순). 숨김 폴더(`.`로 시작)는 건너뛴다.
    ///
    /// # Errors
    /// `root`를 읽을 수 없으면 I/O 에러.
    pub fn list_files(root: &Path) -> io::Result<Vec<std::path::PathBuf>> {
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

    /// 부모 디렉터리를 만든 뒤 바이트를 파일에 통째로 쓴다.
    ///
    /// # Errors
    /// 디렉터리를 만들거나 파일을 쓸 수 없으면 I/O 에러를 돌려준다.
    pub fn write_output_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
        ensure_parent(path)?;
        fs::write(path, bytes)
    }
}

pub mod jobs;

pub mod thread {
    //! 스레드 생성. 다른 크레이트는 `std::thread::spawn` 대신 이것을 쓴다
    //! (웹 등 스레드가 없는 플랫폼의 처리를 한곳에 모으기 위해).

    use std::io;

    /// 이름 붙은 백그라운드 스레드를 띄운다 (디버거·프로파일러에 이름이 보인다).
    ///
    /// # Errors
    /// OS가 스레드를 만들지 못하면 I/O 에러.
    pub fn spawn_named<F>(name: &str, body: F) -> io::Result<()>
    where
        F: FnOnce() + Send + 'static,
    {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)
            .map(drop)
    }
}

pub mod alloc {
    //! 힙 할당 집계 (UE `stat memory`, Memory Insights의 가장 작은 버전).
    //!
    //! `alloc-stats` 기능(엔진의 `profiling` 기능이 켬)이 있을 때만 전역 할당자를 감싸 횟수·바이트를 센다.
    //! 없으면 [`stats`]가 `None`이고 비용도 0이다. 할당마다 원자 연산 3~4개가 더해진다.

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

    /// 이 스레드가 지금까지 한 힙 할당 횟수. 다른 스레드(원격 서버, 테스트 하네스)의 할당이 섞이지 않는다.
    /// 이 빌드에 집계 기능이 없으면 `None`.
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
            // const 초기화라 첫 접근에도 할당하지 않는다 (할당자 안에서 써도 안전).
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
            // 스레드 종료 중이면 셀이 이미 없을 수 있다 — 그때는 세지 않는다.
            let _ = THREAD_ALLOCS.try_with(|c| c.set(c.get() + 1));
        }

        pub fn thread_allocations() -> u64 {
            THREAD_ALLOCS.try_with(Cell::get).unwrap_or(0)
        }

        fn removed(size: usize) {
            LIVE.fetch_sub(size as u64, Ordering::Relaxed);
            FREES.fetch_add(1, Ordering::Relaxed);
        }

        // SAFETY: 모든 메서드는 같은 인자로 `System`을 호출할 뿐이고, 계수는 원자 연산이라
        // 할당자의 계약(정렬·크기·스레드 안전성)을 바꾸지 않는다.
        unsafe impl GlobalAlloc for Counting {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                // SAFETY: 호출자가 GlobalAlloc::alloc의 계약을 지켰고, 그대로 전달한다.
                let ptr = unsafe { System.alloc(layout) };
                if !ptr.is_null() {
                    added(layout.size());
                }
                ptr
            }

            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                // SAFETY: ptr은 이 할당자(=System)가 같은 layout으로 준 것이다.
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
                // SAFETY: ptr·layout은 이 할당자가 준 것이고 new_size 계약은 호출자가 지켰다.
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
    //! OS에 설치된 글꼴 찾기. 개발 도구 UI(egui)의 기본 글꼴에는 한글이 없어서 OS 글꼴을 보조로 쓴다.

    use std::path::Path;

    /// 한중일 문자가 들어 있는 시스템 글꼴 파일 후보 (먼저 있는 것을 쓴다).
    #[cfg(target_os = "windows")]
    const CJK_FONTS: &[&str] = &["C:/Windows/Fonts/malgun.ttf", "C:/Windows/Fonts/gulim.ttc"];
    /// 한중일 문자가 들어 있는 시스템 글꼴 파일 후보 (먼저 있는 것을 쓴다).
    #[cfg(target_os = "macos")]
    const CJK_FONTS: &[&str] = &[
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
    ];
    /// 한중일 문자가 들어 있는 시스템 글꼴 파일 후보 (먼저 있는 것을 쓴다).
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

/// 핫패치(라이브 코딩 1단) 저수준 도구. 이 엔진에서 실행 중인 코드를 바꾸는 unsafe는 여기에만 있다.
pub mod hotpatch {
    /// 크기 0이고 drop이 없는 값(함수 아이템, 캡처 없는 클로저)의 복사본. 그 밖의 타입은 `None`.
    ///
    /// 시스템 함수를 `subsecond::HotFn`에 값으로 넘기기 위해 쓴다 (`&mut F`를 넘기면 크기가 8바이트라
    /// subsecond가 함수 포인터로 오인한다 — `docs/spikes/subsecond.md` 실험 A). 시스템 함수 외에는 쓰지 않는다
    /// (크기 0 타입에 "하나뿐" 같은 불변식이 있으면 복사가 그것을 깬다).
    #[must_use]
    #[expect(
        unsafe_code,
        reason = "크기 0 타입의 값 복사 — 읽을 바이트가 없어 ptr::read가 항상 같은 값을 만든다"
    )]
    pub fn zst_copy<T>(value: &T) -> Option<T> {
        if size_of::<T>() == 0 && !std::mem::needs_drop::<T>() {
            // SAFETY: T는 크기 0이라 읽을 바이트가 없고, `value`는 정렬된 유효한 참조다. drop이 없으므로
            // 복사본과 원본이 함께 있어도 해제가 두 번 일어나지 않는다.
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
    pub fn apply(table: subsecond::JumpTable) -> Result<(), String> {
        // SAFETY: 테이블은 dx가 이 프로세스(pid·ASLR 기준 주소 확인됨)를 위해 링크한 것이고,
        // 프레임 경계에서 호출되므로 패치 대상 시스템 함수가 실행 중이 아니다.
        unsafe { subsecond::apply_patch(table) }.map_err(|e| format!("{e:?}"))
    }
}

pub mod clock {
    //! 벽시계 시각. 파일 이름·로그 같은 진단 용도 전용이다.
    //! 게임 시뮬레이션은 반드시 `Time` 리소스를 쓴다 (결정성, 코딩 표준 §9).

    use std::time::{SystemTime, UNIX_EPOCH};

    /// 유닉스 시각(밀리초). 시스템 시계가 1970년 이전이면 0.
    #[must_use]
    pub fn unix_millis() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    }

    /// 유닉스 시각 (네트워크 연결 토큰의 만료 시각 계산용).
    #[must_use]
    pub fn unix_time() -> std::time::Duration {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
    }
}

pub mod net {
    //! UDP 소켓 (게임 네트워크, M8). 논블로킹: 받을 것이 없으면 바로 돌아온다 (게임 루프를 멈추지 않는다).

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

        /// 보낸다. 실패(버퍼 가득 등)는 UDP답게 잃은 패킷으로 본다 → 에러만 돌려준다.
        ///
        /// # Errors
        /// OS가 보내기를 거부하면.
        pub fn send_to(&self, bytes: &[u8], to: SocketAddr) -> io::Result<()> {
            self.socket.send_to(bytes, to).map(|_| ())
        }

        /// 도착한 패킷 하나 (없으면 `None`). Windows는 상대가 닫힌 포트로 보낸 뒤 `ConnectionReset`을 주는데, 이것도 건너뛴다.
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
