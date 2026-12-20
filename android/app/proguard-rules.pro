# JNA (exigido pelo UniFFI)
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-keepnames class * extends com.sun.jna.Structure
-keepclassmembers class * extends com.sun.jna.Structure {
    public *;
}

# Bindings Kotlin gerados pelo UniFFI
-keep class uniffi.zerovc_ffi.** { *; }
-keepclassmembers class uniffi.zerovc_ffi.** { *; }

# LiveKit / WebRTC
-keep class io.livekit.** { *; }
-keep class livekit.** { *; }
-keep class org.webrtc.** { *; }
-dontwarn org.webrtc.**
-dontwarn java.awt.**
-dontwarn com.sun.jna.**

# Coroutines / JSON
-keepattributes Signature, InnerClasses, EnclosingMethod
-keepattributes RuntimeVisibleAnnotations, RuntimeVisibleParameterAnnotations
