package com.android.tools.build.bundletool.androidtools;

import com.android.tools.build.bundletool.androidtools.CommandExecutor.CommandOptions;
import com.google.auto.value.AutoValue;
import com.google.common.collect.ImmutableList;
import java.nio.file.Path;
import java.time.Duration;
import java.util.Optional;

/** Exposes aapt2 commands used by Bundle Tool. */
public interface Aapt2Command {

  void convertApkProtoToBinary(Path protoApk, Path binaryApk, ConvertOptions convertOptions);

  void optimizeToSparseResourceTables(Path originalApk, Path outputApk);

  /** Dumps the badging information of an .apk/.apex file, returning a String per line of out. */
  default ImmutableList<String> dumpBadging(Path apkPath) {
    throw new UnsupportedOperationException("Not implemented");
  }

}
