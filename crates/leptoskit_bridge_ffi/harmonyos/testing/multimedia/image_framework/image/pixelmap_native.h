// The PixelMap calls the bridge makes, which these tests never reach.
#pragma once
#include <node_api.h>
#include <cstddef>
#include <cstdint>

struct OH_PixelmapNative;
struct OH_Pixelmap_InitializationOptions;
enum Image_ErrorCode { IMAGE_SUCCESS = 0, IMAGE_FAILURE = 1 };
constexpr int32_t PIXEL_FORMAT_RGBA_8888 = 3;
constexpr int32_t PIXELMAP_ALPHA_TYPE_PREMULTIPLIED = 2;

inline Image_ErrorCode OH_PixelmapInitializationOptions_Create(OH_Pixelmap_InitializationOptions **) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapInitializationOptions_Release(OH_Pixelmap_InitializationOptions *) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapInitializationOptions_SetWidth(OH_Pixelmap_InitializationOptions *, uint32_t) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapInitializationOptions_SetHeight(OH_Pixelmap_InitializationOptions *, uint32_t) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapInitializationOptions_SetPixelFormat(OH_Pixelmap_InitializationOptions *, int32_t) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapInitializationOptions_SetAlphaType(OH_Pixelmap_InitializationOptions *, int32_t) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapNative_CreateEmptyPixelmap(OH_Pixelmap_InitializationOptions *, OH_PixelmapNative **) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapNative_Release(OH_PixelmapNative *) { return IMAGE_FAILURE; }
inline Image_ErrorCode OH_PixelmapNative_WritePixels(OH_PixelmapNative *, uint8_t *, size_t) {
    return IMAGE_FAILURE;
}
inline Image_ErrorCode OH_PixelmapNative_ConvertPixelmapNativeToNapi(napi_env, OH_PixelmapNative *, napi_value *) {
    return IMAGE_FAILURE;
}
