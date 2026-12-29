import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';

class _Frame extends StatelessWidget {
  const _Frame({required this.title, required this.sub, required this.children});
  final String title;
  final String sub;
  final List<Widget> children;
  @override
  Widget build(BuildContext context) => Scaffold(
        body: SafeArea(
          child: Center(
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(24),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 420),
                child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                  Row(children: [
                    ClipRRect(borderRadius: BorderRadius.circular(8), child: Image.asset('assets/mark.png', width: 36, height: 36)),
                    const SizedBox(width: 10),
                    const Text('ManthanHR', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w700)),
                  ]),
                  const SizedBox(height: 32),
                  Text(title, style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w700)),
                  const SizedBox(height: 6),
                  Text(sub, style: const TextStyle(color: muted)),
                  const SizedBox(height: 24),
                  ...children,
                ]),
              ),
            ),
          ),
        ),
      );
}

class ServerScreen extends StatefulWidget {
  const ServerScreen({super.key, required this.onSaved});
  final VoidCallback onSaved;
  @override
  State<ServerScreen> createState() => _ServerScreenState();
}

class _ServerScreenState extends State<ServerScreen> {
  final _url = TextEditingController();
  String? _err;
  bool _busy = false;

  Future<void> _save() async {
    setState(() { _busy = true; _err = null; });
    try {
      await Api.instance.setServer(_url.text);
      widget.onSaved();
    } catch (e) {
      setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _Frame(
        title: 'Connect to your server',
        sub: 'Type the address your company uses for ManthanHR, such as hr.yourcompany.com.',
        children: [
          TextField(controller: _url, keyboardType: TextInputType.url, autocorrect: false, decoration: const InputDecoration(labelText: 'Server address'), onSubmitted: (_) => _save()),
          if (_err != null) Padding(padding: const EdgeInsets.only(top: 12), child: Text(_err!, style: const TextStyle(color: Color(0xFFB42318)))),
          const SizedBox(height: 16),
          FilledButton(onPressed: _busy ? null : _save, child: Text(_busy ? 'Checking…' : 'Continue')),
        ],
      );
}

class LoginScreen extends StatefulWidget {
  const LoginScreen({super.key, required this.session, required this.onChangeServer});
  final Session session;
  final VoidCallback onChangeServer;
  @override
  State<LoginScreen> createState() => _LoginScreenState();
}

class _LoginScreenState extends State<LoginScreen> {
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _code = TextEditingController();
  String? _challenge;
  String? _err;
  bool _busy = false;

  Future<void> _go() async {
    setState(() { _busy = true; _err = null; });
    try {
      if (_challenge != null) {
        await widget.session.verifyCode(_challenge!, _code.text.trim());
      } else {
        final c = await widget.session.signIn(_email.text.trim(), _password.text);
        if (c != null) { _password.clear(); setState(() => _challenge = c); return; }
      }
      if (widget.session.boot == null) setState(() => _err = widget.session.error ?? "Couldn't sign in.");
    } catch (e) {
      setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => _Frame(
        title: 'Sign in',
        sub: 'Using ${Api.instance.server ?? 'your server'}',
        children: [
          if (_challenge != null) ...[
            TextField(controller: _code, keyboardType: TextInputType.number, autofocus: true, autofillHints: const [AutofillHints.oneTimeCode], decoration: const InputDecoration(labelText: 'Code from your authenticator app', helperText: 'Or one of your recovery codes'), onSubmitted: (_) => _go()),
            TextButton(onPressed: () => setState(() { _challenge = null; _code.clear(); _err = null; }), child: const Text('Start again')),
          ] else ...[
            TextField(controller: _email, keyboardType: TextInputType.emailAddress, autocorrect: false, autofillHints: const [AutofillHints.email], decoration: const InputDecoration(labelText: 'Work email')),
            const SizedBox(height: 12),
            TextField(controller: _password, obscureText: true, autofillHints: const [AutofillHints.password], decoration: const InputDecoration(labelText: 'Password'), onSubmitted: (_) => _go()),
          ],
          if (_err != null) Padding(padding: const EdgeInsets.only(top: 12), child: Text(_err!, style: const TextStyle(color: Color(0xFFB42318)))),
          const SizedBox(height: 16),
          FilledButton(onPressed: _busy ? null : _go, child: Text(_busy ? 'Signing in…' : _challenge != null ? 'Check code' : 'Sign in')),
          TextButton(onPressed: widget.onChangeServer, child: const Text('Use another server')),
          const Text('Forgot your password? Ask your ManthanHR admin to set a new one.', textAlign: TextAlign.center, style: TextStyle(color: muted, fontSize: 12)),
        ],
      );
}
