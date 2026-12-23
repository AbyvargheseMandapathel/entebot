import 'dart:async';
import 'dart:convert';
import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'credentials.dart';

/// Push notifications from the desktop, through Firebase Cloud Messaging. A notification says only what kind of
/// thing happened ("approval needed", "new reply"). Tapping it opens the app, which reads the details over the
/// encrypted link. Without a Firebase set-up in this build (no google-services.json) push stays off and
/// nothing else changes.
class Push {
  static StreamSubscription<String>? _refresh;

  /// Tell the account service where to send this phone's notifications. Safe to call on every start.
  static Future<void> register(Credentials c) async {
    try {
      if (Firebase.apps.isEmpty) await Firebase.initializeApp();
    } catch (e) {
      debugPrint('push: off, Firebase is not set up in this build ($e)');
      return;
    }
    try {
      final m = FirebaseMessaging.instance;
      final s = await m.requestPermission(); // Android 13 and later ask the user once
      if (s.authorizationStatus == AuthorizationStatus.denied) {
        await putToken(c, null);
        return;
      }
      // The token API, not the newer opt-in registration by installation id (FID): the account service sends to
      // tokens. Moving to FIDs means changing both sides together.
      // ignore: deprecated_member_use
      final t = await m.getToken();
      if (t != null) await putToken(c, t);
      await _refresh?.cancel();
      // ignore: deprecated_member_use
      _refresh = m.onTokenRefresh.listen((t) => putToken(c, t));
    } catch (e) {
      debugPrint('push: could not register ($e)');
    }
  }

  /// Unpairing: stop notifications for this phone. Best effort, since the desktop may already have removed it.
  static Future<void> unregister(Credentials c) async {
    await _refresh?.cancel();
    _refresh = null;
    try {
      await putToken(c, null);
      // ignore: deprecated_member_use
      if (Firebase.apps.isNotEmpty) await FirebaseMessaging.instance.deleteToken();
    } catch (_) {}
  }

  /// `PUT /v1/push/token` with the phone's session; a null token turns notifications off.
  static Future<bool> putToken(Credentials c, String? token, {http.Client? client}) async {
    final h = client ?? http.Client();
    try {
      final r = await h.put(Uri.parse('${c.accountUrl}/v1/push/token'),
          headers: {'content-type': 'application/json', 'authorization': 'Bearer ${c.session}'}, body: jsonEncode({'token': token}));
      return r.statusCode == 204;
    } catch (_) {
      return false;
    } finally {
      if (client == null) h.close();
    }
  }
}
