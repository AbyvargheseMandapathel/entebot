import 'package:connectivity_plus/connectivity_plus.dart';

/// What the phone knows about its own network. Kept behind an interface so the reconnect logic can be tested.
abstract class NetworkWatcher {
  /// Whether any network (Wi-Fi, mobile data, ...) is up right now.
  Future<bool> isOnline();

  /// Fires whenever the set of networks changes, including Wi-Fi to mobile data while both stay online:
  /// the old connection is then on a path that no longer exists. The value says whether anything is up now.
  Stream<bool> get changes;
}

class ConnectivityPlusWatcher implements NetworkWatcher {
  final _c = Connectivity();
  static bool _up(List<ConnectivityResult> r) => r.any((x) => x != ConnectivityResult.none);

  @override
  Future<bool> isOnline() async => _up(await _c.checkConnectivity());

  @override
  Stream<bool> get changes => _c.onConnectivityChanged.map(_up);
}
