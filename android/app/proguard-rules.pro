# MVP 阶段不混淆（isMinifyEnabled = false）。
# 若后续开启 R8，需要保留 JNI 入口：
# -keepclasseswithmembernames class com.ruic.musicdock.NativeEngine {
#     native <methods>;
# }