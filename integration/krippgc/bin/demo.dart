import 'dart:io';
import 'dart:typed_data';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;
import 'package:kompak_flutter/kompak_flutter.dart' as k;
import 'package:krippgc_flutter/krippgc_flutter.dart' as crypto;

// Test a known KPK1 payload. No guessing the format from arbitrary plaintext.
Future<void> main(List<String> args) async {
  if (args.length < 2 || args.length > 3)
    throw ArgumentError('demo.dart <kompak> <krippgc> [photo]');
  await k.KompakBridge.init(
      externalLibrary: ExternalLibrary.open(File(args[0]).absolute.path));
  await crypto.KripPgcBridge.init(
      externalLibrary: ExternalLibrary.open(File(args[1]).absolute.path));
  final dir = await Directory.systemTemp.createTemp('kompak-e2e-');
  String path(String name) => File.fromUri(dir.uri.resolve(name)).path;
  Uint8List testPassword() => Uint8List.fromList('only for tests'.codeUnits);
  try {
    final alice = await crypto.createIdentity(password: testPassword());
    final bob = await crypto.createIdentity(password: testPassword());
    if (args.length == 3) {
      final timer = Stopwatch()..start();
      final report = await k.compressPhoto(
          inputPath: args[2],
          outputPath: path('main.webp'),
          thumbnailPath: path('preview.webp'));
      timer.stop();
      print(
          'Foto ${report.originalBytes} → ${report.outputBytes} byte (${report.format}, asli=${report.usedOriginal}), ${report.width}×${report.height}, thumbnail ${report.thumbnailBytes} byte, ${timer.elapsedMilliseconds} ms');
      for (final entry
          in [report.selectedPath, path('preview.webp')].asMap().entries) {
        final encrypted = path('${entry.key}.kpgf');
        final restored = path('${entry.key}.restored');
        final keys = await crypto.encrypt(
            inputPath: entry.value,
            payloadPath: encrypted,
            recipients: [alice.publicKey, bob.publicKey]);
        await crypto.decrypt(
            payloadPath: encrypted,
            outputPath: restored,
            envelope: keys[1],
            encryptedIdentity: bob.encryptedIdentity,
            password: testPassword());
        final a = await File(entry.value).readAsBytes();
        final b = await File(restored).readAsBytes();
        if (a.length != b.length ||
            Iterable<int>.generate(a.length).any((i) => a[i] != b[i]))
          throw StateError('Hasil berbeda');
      }
      print('Foto terpilih dan thumbnail identik setelah dekripsi Bob.');
      return;
    }
    final data = 'Duodle' * 100000;
    await File(path('source')).writeAsString(data);
    final packed = await k.compressFile(
        inputPath: path('source'),
        outputPath: path('alice.kpk'),
        maxOutputBytes: 1 << 20);
    if (!packed.outputWritten) throw StateError('Expected KPK1');
    final envelopes = await crypto.encrypt(
        inputPath: path('alice.kpk'),
        payloadPath: path('shared.kpgf'),
        recipients: [alice.publicKey, bob.publicKey]);
    Future<void> open(Uint8List envelope) => crypto.decrypt(
        payloadPath: path('shared.kpgf'),
        outputPath: path('bob.kpk'),
        envelope: envelope,
        encryptedIdentity: bob.encryptedIdentity,
        password: testPassword());
    try {
      await open(envelopes.first);
      throw StateError('Bob opened the wrong envelope');
    } on crypto.BridgeError catch (e) {
      if (e != crypto.BridgeError.authentication ||
          await File(path('bob.kpk')).exists()) rethrow;
    }
    await open(envelopes[1]);
    await k.decompressFile(
        inputPath: path('bob.kpk'),
        outputPath: path('result'),
        maxOutputBytes: data.length);
    if (await File(path('result')).readAsString() != data)
      throw StateError('Data berbeda');
    print(
        'Asli ${packed.rawBytes} → KPK1 ${packed.packedBytes} → KPGF ${await File(path("shared.kpgf")).length()} byte + ${envelopes.length} envelope. Bob ditolak dengan envelope Alice dan berhasil dengan miliknya. Data identik.');
  } finally {
    await dir.delete(recursive: true);
  }
}
