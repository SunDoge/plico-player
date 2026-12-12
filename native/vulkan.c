#include "video.h"

#include <libavutil/hwcontext_vulkan.h>
#include <stdio.h>
#include <stdlib.h>

struct vulkan_params {
    VkInstance instance;
    VkPhysicalDevice physical;
    VkDevice device;
    const char *const *extensions;
    int extension_count;
    const char *const *instance_extensions;
    int instance_extension_count;
    uint32_t graphics;
    uint32_t decode;
};

struct vulkan_video {
    // Kept first so common FFmpeg video operations can use &video.
    struct player_video video;
    VkDevice device;
    AVBufferRef *avdevice;
    VkPhysicalDeviceVulkan12Features features12;
    VkPhysicalDeviceSynchronization2Features sync;
    VkSemaphore ready;
    VkSemaphore consumed;
};

static enum AVPixelFormat vulkan_format(AVCodecContext *codec, const enum AVPixelFormat *format)
{
    (void) codec;
    for (; *format != AV_PIX_FMT_NONE; ++format)
        if (*format == AV_PIX_FMT_VULKAN)
            return *format;
    return AV_PIX_FMT_NONE;
}

static int configure_decoder(AVCodecContext *codec, void *data)
{
    struct vulkan_video *native = data;
    if (codec->codec_id != AV_CODEC_ID_H264)
        return AVERROR(ENOSYS);

    // All operations on the window's graphics queue are on the window thread.
    codec->thread_count = 1;
    codec->get_format = vulkan_format;
    codec->hw_device_ctx = av_buffer_ref(native->avdevice);
    return codec->hw_device_ctx ? 0 : AVERROR(ENOMEM);
}

static int ffmpeg_device(struct vulkan_video *native, const struct vulkan_params *p)
{
    native->avdevice = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN);
    if (!native->avdevice)
        return AVERROR(ENOMEM);
    AVHWDeviceContext *hw = (void *) native->avdevice->data;
    AVVulkanDeviceContext *vk = hw->hwctx;
    vk->get_proc_addr = vkGetInstanceProcAddr;
    vk->inst = p->instance;
    vk->phys_dev = p->physical;
    vk->act_dev = p->device;
    vk->enabled_inst_extensions = p->instance_extensions;
    vk->nb_enabled_inst_extensions = p->instance_extension_count;
    vk->enabled_dev_extensions = p->extensions;
    vk->nb_enabled_dev_extensions = p->extension_count;
    vk->device_features = (VkPhysicalDeviceFeatures2) {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
        .pNext = &native->sync,
    };
    vk->qf[0] = (AVVulkanDeviceQueueFamily) {
        .idx = p->graphics,
        .num = 1,
        .flags = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
    };
    vk->nb_qf = p->graphics == p->decode ? 1 : 2;
    AVVulkanDeviceQueueFamily *decode = &vk->qf[vk->nb_qf - 1];
    decode->idx = p->decode;
    decode->num = 1;
    decode->flags |= VK_QUEUE_VIDEO_DECODE_BIT_KHR;
    decode->video_caps = VK_VIDEO_CODEC_OPERATION_DECODE_H264_BIT_KHR;
#if FF_API_VULKAN_FIXED_QUEUES
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
    vk->queue_family_index = p->graphics;
    vk->queue_family_tx_index = p->graphics;
    vk->queue_family_comp_index = p->graphics;
    vk->queue_family_decode_index = p->decode;
    vk->queue_family_encode_index = -1;
    vk->nb_graphics_queues = vk->nb_tx_queues = vk->nb_comp_queues = vk->nb_decode_queues = 1;
#pragma GCC diagnostic pop
#endif
    return av_hwdevice_ctx_init(native->avdevice);
}

void video_vulkan_close(struct vulkan_video *native)
{
    if (!native)
        return;
    if (native->video.vk)
        pl_gpu_finish(native->video.vk->gpu);
    vkDeviceWaitIdle(native->device);
    av_buffer_unref(&native->avdevice);
    if (native->ready)
        vkDestroySemaphore(native->device, native->ready, NULL);
    if (native->consumed)
        vkDestroySemaphore(native->device, native->consumed, NULL);
    // player_video is the first member of this allocation.
    video_close(&native->video);
}

struct vulkan_video *video_vulkan_open(const char *path, const struct vulkan_params *p,
                                      VkSemaphore *ready, VkSemaphore *consumed, char *error)
{
    struct vulkan_video *native = calloc(1, sizeof(*native));
    if (!native) {
        media_error(error, "Allocate Vulkan video", AVERROR(ENOMEM));
        return NULL;
    }
    native->device = p->device;
    native->features12 = (VkPhysicalDeviceVulkan12Features) {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
        .timelineSemaphore = VK_TRUE,
        .hostQueryReset = VK_TRUE,
    };
    native->sync = (VkPhysicalDeviceSynchronization2Features) {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SYNCHRONIZATION_2_FEATURES,
        .pNext = &native->features12,
        .synchronization2 = VK_TRUE,
    };
    int result = ffmpeg_device(native, p);
    if (result >= 0)
        result = media_open_with_decoder(&native->video.stream, path, AVMEDIA_TYPE_VIDEO,
                                         configure_decoder, native);
    if (result) {
        media_error(error, "Open FFmpeg Vulkan Video", result == 1 ? AVERROR_STREAM_NOT_FOUND : result);
        goto fail;
    }

    native->video.log = pl_log_create(PL_API_VER, pl_log_params(
        .log_cb = pl_log_simple, .log_priv = stderr, .log_level = PL_LOG_WARN,
    ));
    VkPhysicalDeviceFeatures2 features = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
        .pNext = &native->sync,
    };
    native->video.vk = pl_vulkan_import(native->video.log, pl_vulkan_import_params(
        .instance = p->instance,
        .phys_device = p->physical,
        .device = p->device,
        .extensions = p->extensions,
        .num_extensions = p->extension_count,
        .queue_graphics = { .index = p->graphics, .count = 1 },
        .features = &features,
    ));
    if (!native->video.vk)
        goto fail_vulkan;
    native->video.renderer = pl_renderer_create(native->video.log, native->video.vk->gpu);
    if (!native->video.renderer)
        goto fail_vulkan;

    VkSemaphoreTypeCreateInfo timeline = {
        .sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO,
        .semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE,
    };
    VkSemaphoreCreateInfo semaphore = {
        .sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO,
        .pNext = &timeline,
    };
    if (vkCreateSemaphore(p->device, &semaphore, NULL, &native->ready) != VK_SUCCESS ||
        vkCreateSemaphore(p->device, &semaphore, NULL, &native->consumed) != VK_SUCCESS)
        goto fail_vulkan;
    *ready = native->ready;
    *consumed = native->consumed;
    return native;

fail_vulkan:
    snprintf(error, PLAYER_ERROR_SIZE, "Could not initialize shared-device libplacebo rendering");
fail:
    video_vulkan_close(native);
    return NULL;
}

int video_vulkan_target(struct vulkan_video *native, VkImage image, uint32_t width, uint32_t height)
{
    pl_gpu gpu = native->video.vk->gpu;
    pl_tex_destroy(gpu, &native->video.output);
    native->video.output = pl_vulkan_wrap(gpu, pl_vulkan_wrap_params(
        .image = image,
        .width = width,
        .height = height,
        .format = VK_FORMAT_R8G8B8A8_UNORM,
        .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT,
    ));
    return native->video.output && pl_vulkan_unwrap(gpu, native->video.output, NULL, NULL) == image;
}

bool video_check_direct_input(pl_gpu gpu, const struct pl_frame *mapped, const AVFrame *frame)
{
    if (frame->format != AV_PIX_FMT_VULKAN)
        return false;
    const AVVkFrame *vk = (const void *) frame->data[0];
    for (int i = 0; i < mapped->num_planes; ++i) {
        VkImage expected = vk->img[i] ? vk->img[i] : vk->img[0];
        if (pl_vulkan_unwrap(gpu, mapped->planes[i].texture, NULL, NULL) != expected)
            return false;
    }
    return true;
}

int video_vulkan_render(struct vulkan_video *native, uint64_t revision)
{
    pl_gpu gpu = native->video.vk->gpu;
    pl_tex target = native->video.output;
    pl_vulkan_release_ex(gpu, pl_vulkan_release_params(
        .tex = target,
        .layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .qf = VK_QUEUE_FAMILY_IGNORED,
        .semaphore = { native->consumed, revision },
    ));
    if (!video_draw(&native->video, target, true))
        return 0;
    if (!pl_vulkan_hold_ex(gpu, pl_vulkan_hold_params(
        .tex = target,
        .layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .qf = VK_QUEUE_FAMILY_IGNORED,
        .semaphore = { native->ready, revision },
    )))
        return 0;
    pl_gpu_flush(gpu);
    return 1;
}
