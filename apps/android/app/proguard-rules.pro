# JNA finds its native methods and structures by name, through reflection.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**
# The generated UniFFI bindings are called back from Rust and use JNA structures.
-keep class uniffi.mic_android.** { *; }
