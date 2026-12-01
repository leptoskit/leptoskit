# R8 keep rules for the Kotlin members the JNI library reaches by name. The
# CLI copies this file to .leptoskit/android/proguard-rules.pro on every
# Android build, so the rules always match the native code they guard. Keep
# each rule to the members a GetMethodID or FindClass call names: anything
# broader undoes release shrinking.

# bridge.cpp finds NativeRequest and PluginException by name and constructs
# them; plugins build against the rest of the bridge.
-keep class dev.leptoskit.bridge.** { *; }

# app.cpp looks these callbacks up on the receiver's class; the class itself
# may be renamed.
-keepclassmembers class dev.leptoskit.mobile.NativeServiceOwner {
    void wake();
    void close(long);
}
-keepclassmembers class dev.leptoskit.mobile.NativeRustAsync$Completion {
    void completed(long);
}
-keepclassmembers class dev.leptoskit.mobile.NativeTextMeasurer {
    float[] measure(byte[], float, int, int, float, boolean, float);
}
-keepclassmembers class dev.leptoskit.mobile.GuestNotifier {
    void notified();
}
# app.cpp calls the 3D view's waker and asset reader, static members of
# NativeScene3d; the waker's signature names NativeScene3dView, so that name
# stays too.
-keepclassmembers class dev.leptoskit.mobile.NativeScene3d {
    static void wake(dev.leptoskit.mobile.NativeScene3dView);
    static byte[] readAsset(android.content.res.AssetManager, byte[]);
}
-keepnames class dev.leptoskit.mobile.NativeScene3dView

# The location and recorder plugins read the background plugin's service state
# by name, so apps without that plugin still build; R8 would rename it.
-keep class dev.leptoskit.plugins.background.BackgroundState {
    boolean running;
    int serviceTypes;
}
