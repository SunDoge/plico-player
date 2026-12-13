import os
from conan import ConanFile
from conan.tools.files import get, unzip, check_sha256
from conan.tools.build import build_jobs

class PlayerFFmpeg(ConanFile):
    name = "player-ffmpeg"
    version = "7.1.5"
    package_type = "shared-library"
    settings = "os", "arch", "compiler", "build_type"
    options = {"vulkan": [True, False]}
    default_options = {"vulkan": True}
    tool_requires = "nasm/2.16.01"

    def source(self):
        digest = "de668509caf9e35e3cd162473441fdb29538c6d96ed080292b3cf9e6fc5d558f"
        path = os.environ.get("FF_SOURCE")
        if path:
            check_sha256(self, path, digest)
            unzip(self, path, strip_root=True)
        else:
            get(self, f"https://ffmpeg.org/releases/ffmpeg-{self.version}.tar.xz",
                sha256=digest, strip_root=True)

    def build(self):
        vk = "--enable-vulkan --enable-hwaccel=h264_vulkan" if self.options.vulkan else "--disable-vulkan"
        self.run(f"./configure --prefix=/ --disable-static --enable-shared --disable-debug "
                 "--disable-autodetect --disable-programs --disable-doc --disable-network "
                 "--disable-avfilter --disable-avdevice --disable-swscale --disable-everything "
                 "--enable-protocol=file --enable-demuxer=mov,wav --enable-parser=h264,aac "
                 f"--enable-decoder=h264,aac,pcm_s16le {vk}")
        self.run(f"make -j{build_jobs(self)}")

    def package(self):
        self.run(f'make install DESTDIR="{self.package_folder}"')
