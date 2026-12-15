# JNA and UniFFI generated bindings
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**
-keep class uniffi.** { *; }

# Filament JNI bridges
-keep class com.google.android.filament.** { *; }
