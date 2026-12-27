/* Настройки сборки FFmpeg, одни на все системы. Обычно этот файл пишет configure, отдельно для каждой
 * системы и каждого компилятора; здесь он написан руками, поэтому для сборки не нужны ни configure, ни
 * make. Списки форматов лежат рядом: их пишет configure, а сверяет всё вместе tools/ffmpeg.py.
 *
 * Ответы для Windows и Mac — те, что даёт configure на этих системах. Намеренно выключено то, что для
 * чтения звука не нужно: iconv, случайные числа Windows, имена потоков, число ядер. */

#ifndef FFMPEG_CONFIG_H
#define FFMPEG_CONFIG_H

#define FFMPEG_CONFIGURATION "audio only, see tools/ffmpeg.py"
#define FFMPEG_LICENSE "LGPL version 2.1 or later"
#define FFMPEG_DATADIR ""
#define AVCONV_DATADIR ""
#define CONFIG_THIS_YEAR 2026
#define CC_IDENT ""
#define BUILDSUF ""
#define SLIBSUF ""
#define SWS_MAX_FILTER_SIZE 256
#ifdef __APPLE__
#define EXTERN_PREFIX "_"
#define EXTERN_ASM _
#else
#define EXTERN_PREFIX ""
#define EXTERN_ASM
#endif

/* ---- части библиотек ---- */

#define CONFIG_ADTS_HEADER 1
#define CONFIG_DIRAC_PARSE 1
#define CONFIG_DVPROFILE 1
#define CONFIG_IAMFDEC 1
#define CONFIG_SAFE_BITSTREAM_READER 1

#define CONFIG_AMF 0
#define CONFIG_BZLIB 0
#define CONFIG_CUDA 0
#define CONFIG_D3D11VA 0
#define CONFIG_D3D12VA 0
#define CONFIG_DXVA2 0
#define CONFIG_FRAME_THREAD_ENCODER 0
#define CONFIG_FTRAPV 0
#define CONFIG_GCRYPT 0
#define CONFIG_GRAY 0
#define CONFIG_HARDCODED_TABLES 0
#define CONFIG_ICONV 0
#define CONFIG_LCMS2 0
#define CONFIG_LIBDRM 0
#define CONFIG_LIBLCEVC_DEC 0
#define CONFIG_LIBSOXR 0
#define CONFIG_LINUX_PERF 0
#define CONFIG_MACOS_KPERF 0
#define CONFIG_MEDIACODEC 0
#define CONFIG_MEMORY_POISONING 0
#define CONFIG_ME_CMP 0
#define CONFIG_MPEGVIDEOENCDSP 0
#define CONFIG_NETWORK 0
#define CONFIG_OHCODEC 0
#define CONFIG_OPENCL 0
#define CONFIG_OPENSSL 0
#define CONFIG_OSSFUZZ 0
#define CONFIG_QSV 0
#define CONFIG_SMALL 0
#define CONFIG_VAAPI 0
#define CONFIG_VALGRIND_BACKTRACE 0
#define CONFIG_VDPAU 0
#define CONFIG_VIDEOTOOLBOX 0
#define CONFIG_VULKAN 0
#define CONFIG_ZLIB 0

/* ---- процессор: сборка без ассемблера, поэтому он не важен ---- */

#define ARCH_AARCH64 0
#define ARCH_ARM 0
#define ARCH_LOONGARCH 0
#define ARCH_MIPS 0
#define ARCH_PPC 0
#define ARCH_RISCV 0
#define ARCH_WASM 0
#define ARCH_X86 0
#define ARCH_X86_32 0
#define ARCH_X86_64 0

#define HAVE_AESNI_EXTERNAL 0
#define HAVE_BIGENDIAN 0
#define HAVE_FAST_64BIT 0
#define HAVE_FAST_CLZ 0
#define HAVE_FAST_UNALIGNED 0
#define HAVE_INLINE_ASM 0
#define HAVE_MIPSDSP 0
#define HAVE_MIPSFPU 0
#define HAVE_MMX 0
#define HAVE_MMX_EXTERNAL 0
#define HAVE_MMX_INLINE 0
#define HAVE_MM_EMPTY 0
#define HAVE_SIMD_ALIGN_16 0
#define HAVE_SIMD_ALIGN_32 0
#define HAVE_SIMD_ALIGN_64 0
#define HAVE_X86ASM 0

/* ---- математика: есть у каждого компилятора, которым собирают Studio ---- */

#define HAVE_ATAN2F 1
#define HAVE_ATANF 1
#define HAVE_CBRT 1
#define HAVE_CBRTF 1
#define HAVE_COPYSIGN 1
#define HAVE_COSF 1
#define HAVE_ERF 1
#define HAVE_EXP2 1
#define HAVE_EXP2F 1
#define HAVE_EXPF 1
#define HAVE_HYPOT 1
#define HAVE_ISFINITE 1
#define HAVE_ISINF 1
#define HAVE_ISNAN 1
#define HAVE_LDEXPF 1
#define HAVE_LLRINT 1
#define HAVE_LLRINTF 1
#define HAVE_LOG10F 1
#define HAVE_LOG2 1
#define HAVE_LOG2F 1
#define HAVE_LRINT 1
#define HAVE_LRINTF 1
#define HAVE_POWF 1
#define HAVE_RINT 1
#define HAVE_ROUND 1
#define HAVE_ROUNDF 1
#define HAVE_SINF 1
#define HAVE_TRUNC 1
#define HAVE_TRUNCF 1

/* ---- система ---- */

#define HAVE_ACCESS 1
#define HAVE_ISATTY 1
#define HAVE_PRAGMA_DEPRECATED 1
#define HAVE_TEMPNAM 1
#define HAVE_THREADS 1

#define HAVE_BCRYPT 0
#define HAVE_CLOSESOCKET 0
#define HAVE_ELF_AUX_INFO 0
#define HAVE_GETAUXVAL 0
#define HAVE_GETHRTIME 0
#define HAVE_GLOB 0
#define HAVE_OS2THREADS 0
#define HAVE_POLL_H 0
#define HAVE_PRCTL 0
#define HAVE_PTHREAD_NP_H 0
#define HAVE_PTHREAD_SETNAME_NP 0
#define HAVE_PTHREAD_SET_NAME_NP 0
#define HAVE_SCHED_GETAFFINITY 0
#define HAVE_SOCKLEN_T 0
#define HAVE_STRUCT_POLLFD 0
#define HAVE_SYSCTL 0
#define HAVE_UWP 0
#define HAVE_VALGRIND_VALGRIND_H 0
#define HAVE_WINRT 0
#define HAVE_WINSOCK2_H 0

/* Windows, обоими компиляторами: MSVC и MinGW. */
#ifdef _WIN32
#define HAVE_ALIGNED_MALLOC 1
#define HAVE_DIRECT_H 1
#define HAVE_DOS_PATHS 1
#define HAVE_GETPROCESSAFFINITYMASK 1
#define HAVE_GETSTDHANDLE 1
#define HAVE_GETSYSTEMTIMEASFILETIME 1
#define HAVE_IO_H 1
#define HAVE_MALLOC_H 1
#define HAVE_SETCONSOLETEXTATTRIBUTE 1
#define HAVE_SETMODE 1
#define HAVE_SLEEP 1
#define HAVE_W32THREADS 1
#define HAVE_WINDOWS_H 1
#else
#define HAVE_ALIGNED_MALLOC 0
#define HAVE_DIRECT_H 0
#define HAVE_DOS_PATHS 0
#define HAVE_GETPROCESSAFFINITYMASK 0
#define HAVE_GETSTDHANDLE 0
#define HAVE_GETSYSTEMTIMEASFILETIME 0
#define HAVE_IO_H 0
#define HAVE_SETCONSOLETEXTATTRIBUTE 0
#define HAVE_SETMODE 0
#define HAVE_SLEEP 0
#define HAVE_W32THREADS 0
#define HAVE_WINDOWS_H 0
#endif

/* Mac и Linux. */
#ifndef _WIN32
#define HAVE_CLOCK_GETTIME 1
#define HAVE_FCNTL 1
#define HAVE_LSTAT 1
#define HAVE_NANOSLEEP 1
#define HAVE_POSIX_MEMALIGN 1
#define HAVE_PTHREADS 1
#define HAVE_STRERROR_R 1
#define HAVE_SYSCONF 1
#else
#define HAVE_CLOCK_GETTIME 0
#define HAVE_FCNTL 0
#define HAVE_LSTAT 0
#define HAVE_NANOSLEEP 0
#define HAVE_POSIX_MEMALIGN 0
#define HAVE_PTHREADS 0
#define HAVE_STRERROR_R 0
#define HAVE_SYSCONF 0
#endif

/* То, что есть везде, кроме MSVC. */
#ifndef _MSC_VER
#define HAVE_DIRENT_H 1
#define HAVE_GETTIMEOFDAY 1
#define HAVE_GMTIME_R 1
#define HAVE_LIBC_MSVCRT 0
#define HAVE_LOCALTIME_R 1
#define HAVE_MKSTEMP 1
#define HAVE_SYS_PARAM_H 1
#define HAVE_UNISTD_H 1
#define HAVE_USLEEP 1
#else
#define HAVE_DIRENT_H 0
#define HAVE_GETTIMEOFDAY 0
#define HAVE_GMTIME_R 0
#define HAVE_LIBC_MSVCRT 1
#define HAVE_LOCALTIME_R 0
#define HAVE_MKSTEMP 0
#define HAVE_SYS_PARAM_H 0
#define HAVE_UNISTD_H 0
#define HAVE_USLEEP 0
#endif

#ifdef __APPLE__
#define HAVE_ARC4RANDOM_BUF 1
#define HAVE_MACH_ABSOLUTE_TIME 1
#else
#define HAVE_ARC4RANDOM_BUF 0
#define HAVE_MACH_ABSOLUTE_TIME 0
#endif

#ifdef __linux__
#define HAVE_MALLOC_H 1
#define HAVE_MEMALIGN 1
#else
#define HAVE_MEMALIGN 0
#endif
#ifdef __APPLE__
#define HAVE_MALLOC_H 0
#endif

#endif
