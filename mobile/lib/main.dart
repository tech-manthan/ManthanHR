import 'package:material_ui/material_ui.dart';

import 'api.dart';
import 'screens/auth.dart';
import 'screens/shell.dart';
import 'session.dart';
import 'util.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await Api.instance.load();
  final session = Session();
  await session.refresh();
  runApp(ManthanHRApp(session: session));
}

class ManthanHRApp extends StatefulWidget {
  const ManthanHRApp({super.key, required this.session});
  final Session session;
  @override
  State<ManthanHRApp> createState() => _ManthanHRAppState();
}

class _ManthanHRAppState extends State<ManthanHRApp> {
  @override
  void initState() {
    super.initState();
    Api.instance.onUnauthorized = () => widget.session.refresh();
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'ManthanHR',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: brand, primary: brand),
        scaffoldBackgroundColor: page,
        appBarTheme: const AppBarTheme(backgroundColor: Colors.white, foregroundColor: ink, elevation: 0, scrolledUnderElevation: 0.5),
        filledButtonTheme: FilledButtonThemeData(style: FilledButton.styleFrom(minimumSize: const Size(44, 44), shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)))),
        outlinedButtonTheme: OutlinedButtonThemeData(style: OutlinedButton.styleFrom(minimumSize: const Size(44, 44), shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)))),
        inputDecorationTheme: const InputDecorationTheme(border: OutlineInputBorder(), isDense: true),
      ),
      home: ListenableBuilder(
        listenable: widget.session,
        builder: (context, _) {
          if (Api.instance.server == null) return ServerScreen(onSaved: () => setState(() {}));
          if (widget.session.boot == null) {
            return LoginScreen(session: widget.session, onChangeServer: () async {
              Api.instance.server = null;
              setState(() {});
            });
          }
          if (widget.session.twoStepSetupNeeded) {
            return Scaffold(body: SafeArea(child: Padding(padding: const EdgeInsets.all(24), child: Column(mainAxisAlignment: MainAxisAlignment.center, children: [
              const Text('Your company requires two-step sign-in. Set it up in ManthanHR on the web or desktop (Settings), then sign in here again.', textAlign: TextAlign.center),
              const SizedBox(height: 16),
              FilledButton(onPressed: widget.session.signOut, child: const Text('Sign out')),
            ]))));
          }
          return Shell(session: widget.session);
        },
      ),
    );
  }
}
