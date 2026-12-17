import 'dart:io';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;
import 'package:kompak_flutter/kompak_flutter.dart';

Future<void> main(List<String> args) async {
  if (args.isEmpty || args.length > 2) {
    throw ArgumentError('dart run bin/smoke.dart <library> [file uji]');
  }
  await KompakBridge.init(
      externalLibrary: ExternalLibrary.open(File(args.first).absolute.path));
  final dir = await Directory.systemTemp.createTemp('kompak-');
  File local(String name) => File.fromUri(dir.uri.resolve(name));
  try {
    final input = args.length == 2
        ? File(args.last)
        : await local('sample').writeAsString('Duodle' * 100000);
    final packed = local('data.kpk');
    final restored = local('restored');
    final report = await compressFile(
        inputPath: input.path,
        outputPath: packed.path,
        maxOutputBytes: 64 << 20);
    print(
        'Asli ${report.rawBytes} byte | KPK1 ${report.packedBytes} byte | ${report.blocks} blok');
    if (!report.outputWritten) {
      if (await packed.exists())
        throw StateError('Kandidat seharusnya dibuang');
      print('Tidak lebih kecil. Pakai file asli tanpa dekompresi.');
      return;
    }
    Future<FileReport> restore(int limit) => decompressFile(
        inputPath: packed.path,
        outputPath: restored.path,
        maxOutputBytes: limit);
    try {
      await restore(report.rawBytes.toInt() - 1);
      throw StateError('Batas terlewati');
    } on KompakError catch (e) {
      if (e != KompakError.outputLimit || await restored.exists()) rethrow;
    }
    await restore(report.rawBytes.toInt());
    final a = await input.readAsBytes();
    final b = await restored.readAsBytes();
    if (a.length != b.length ||
        Iterable<int>.generate(a.length).any((i) => a[i] != b[i])) {
      throw StateError('Hasil berbeda');
    }
    print(
        'Pulih identik. Hemat ${report.rawBytes - report.packedBytes} byte. Batas output teruji.');
  } finally {
    await dir.delete(recursive: true);
  }
}
