// Words on the pages candidates, referees and new hires see, in English and
// Hindi. The team's own screens stay in English for now.
import { useEffect, useState } from 'react';

export type Lang = 'en' | 'hi';
export const LANG_NAMES: Record<Lang, string> = { en: 'English', hi: 'हिन्दी' };

type Dict = Record<string, string>;

const en: Dict = {
  careers: 'Careers',
  work_at: 'Work at {company}',
  open_roles_one: '{n} open role',
  open_roles: '{n} open roles',
  no_roles: 'No open roles right now. Check back soon.',
  view_role: 'View role',
  not_found_page: 'This careers page was not found.',
  role_closed: 'This role is no longer open.',
  all_roles: '← All roles at {company}',
  years_plus: '{n}+ years',
  location_unlisted: 'Location not listed',
  remote: 'Remote',
  full_time: 'Full time', part_time: 'Part time', contract: 'Contract', internship: 'Internship',
  apply_title: 'Apply for this role',
  full_name: 'Full name', email: 'Email', phone: 'Phone', city: 'City',
  profile_link: 'Profile or portfolio link',
  resume: 'Resume',
  resume_hint: 'PDF, Word, RTF, text, or a clear photo of it.',
  data_questions: 'Questions about your data: {email}.',
  agree_privacy: 'I agree to this privacy notice',
  whatsapp_ok: '{company} may message me on WhatsApp about this application (optional; reply STOP any time)',
  attach_resume: 'Please attach your resume.',
  agree_needed: 'Please agree to the privacy notice so the company can consider your application.',
  sending: 'Sending…',
  send_application: 'Send application',
  sent_title: 'Application sent',
  thanks_applying: 'Thanks for applying. The team will be in touch.',
  status_link: 'Keep this private link to see where your application stands, send a newer resume or ask about your data:',
  powered: 'Hiring with ManthanHR',
  language: 'Language',
  link_incomplete: 'This link is incomplete. Open the whole link you were sent.',
  your_applications: 'Your applications',
  hi_where: "Hi {name}, here's where things stand with {company}",
  applied_on: 'applied {date}',
  coming_up: 'Coming up',
  waiting_for_you: 'Waiting for you',
  pick_from_link: 'Pick a time for {title}, from the link the company sent you.',
  test_from_link: '{name}, by {date}, from the link the company sent you.',
  newer_resume: 'Send a newer resume',
  send_resume: 'Send resume',
  ask_company: 'Ask the company',
  what_you_want: "What you'd like",
  details: 'Details',
  send: 'Send',
  waiting_company: 'waiting for the company',
  write_to: 'You can also write to {email}.',
  kind_delete: 'Delete my data', kind_export: 'Send me a copy of my data', kind_correct: 'Correct my details', kind_reschedule: 'Move my interview', kind_other: 'Something else',
  booked: "You're booked",
  see_you: 'See you on {when}.',
  join_from: 'Join from this link at that time:',
  pick_time: 'Pick a time',
  pick_time_for: 'Pick a time for {title}',
  minutes: '{n} minutes',
  your_zone: "Times are in your device's time zone.",
  no_slots: 'None of the offered times is still open. Please ask the company for new ones.',
  handed_in: 'Handed in',
  thanks_in_touch: 'Thank you. The company will be in touch.',
  test: 'Test',
  test_for: '{name} for {company}',
  questions_n: '{n} questions',
  minutes_from_start: ', {n} minutes from when you press Start',
  start: 'Start',
  points: '({n} points)',
  your_answer: 'Your answer',
  link: 'Link',
  other_site: 'Part of this test is on another site:',
  hand_in: 'Hand in',
  thank_you: 'Thank you',
  reference: 'Reference',
  ref_done_already: 'This reference has already been answered.',
  ref_declined: 'You declined to give a reference.',
  ref_sent: 'Your answers were sent.',
  ref_for: 'A reference for {name}',
  ref_intro: '{company} is considering {name} for {job}, and {name} named you as a referee.',
  ref_agree: 'I agree to share these answers with {company}',
  send_answers: 'Send answers',
  ref_decline: "I'd rather not give a reference",
  offer_from: 'Your offer from {company}',
  type_name: 'To accept, type your full name',
  note_optional: 'Note to the company (optional)',
  accept_offer: 'Accept offer',
  decline: 'Decline',
  offer_accepted: 'You accepted this offer. The company will be in touch.',
  offer_declined: 'You declined this offer.',
  offer_closed: 'This offer is no longer open.',
  yes: 'Yes', no: 'No',
  other_jobs_ok: '{company} may email me about other jobs that fit me',
};

const hi: Dict = {
  careers: 'नौकरियाँ',
  work_at: '{company} में काम करें',
  open_roles_one: '{n} पद खाली है',
  open_roles: '{n} पद खाली हैं',
  no_roles: 'अभी कोई पद खाली नहीं है। कुछ समय बाद फिर देखें।',
  view_role: 'पद देखें',
  not_found_page: 'यह करियर पेज नहीं मिला।',
  role_closed: 'यह पद अब खाली नहीं है।',
  all_roles: '← {company} के सभी पद',
  years_plus: '{n}+ साल',
  location_unlisted: 'जगह नहीं बताई गई',
  remote: 'घर से काम',
  full_time: 'पूर्णकालिक', part_time: 'अंशकालिक', contract: 'अनुबंध', internship: 'इंटर्नशिप',
  apply_title: 'इस पद के लिए आवेदन करें',
  full_name: 'पूरा नाम', email: 'ईमेल', phone: 'फ़ोन', city: 'शहर',
  profile_link: 'प्रोफ़ाइल या पोर्टफ़ोलियो लिंक',
  resume: 'रिज़्यूमे',
  resume_hint: 'PDF, Word, RTF, टेक्स्ट, या उसकी साफ़ फ़ोटो।',
  data_questions: 'अपने डेटा के बारे में सवाल: {email}।',
  agree_privacy: 'मैं इस गोपनीयता सूचना से सहमत हूँ',
  whatsapp_ok: '{company} इस आवेदन के बारे में मुझे WhatsApp पर संदेश भेज सकती है (ज़रूरी नहीं; कभी भी STOP लिखें)',
  attach_resume: 'कृपया अपना रिज़्यूमे लगाएँ।',
  agree_needed: 'कृपया गोपनीयता सूचना से सहमति दें, ताकि कंपनी आपके आवेदन पर विचार कर सके।',
  sending: 'भेजा जा रहा है…',
  send_application: 'आवेदन भेजें',
  sent_title: 'आवेदन भेज दिया गया',
  thanks_applying: 'आवेदन के लिए धन्यवाद। टीम आपसे संपर्क करेगी।',
  status_link: 'यह निजी लिंक संभालकर रखें। इससे आप अपने आवेदन की स्थिति देख सकते हैं, नया रिज़्यूमे भेज सकते हैं या अपने डेटा के बारे में पूछ सकते हैं:',
  powered: 'ManthanHR के साथ भर्ती',
  language: 'भाषा',
  link_incomplete: 'यह लिंक अधूरा है। आपको भेजा गया पूरा लिंक खोलें।',
  your_applications: 'आपके आवेदन',
  hi_where: 'नमस्ते {name}, {company} के साथ आपकी स्थिति यह है',
  applied_on: '{date} को आवेदन किया',
  coming_up: 'आगे आने वाले',
  waiting_for_you: 'आपका इंतज़ार है',
  pick_from_link: '{title} के लिए समय चुनें, कंपनी के भेजे लिंक से।',
  test_from_link: '{name}, {date} तक, कंपनी के भेजे लिंक से।',
  newer_resume: 'नया रिज़्यूमे भेजें',
  send_resume: 'रिज़्यूमे भेजें',
  ask_company: 'कंपनी से पूछें',
  what_you_want: 'आप क्या चाहते हैं',
  details: 'विवरण',
  send: 'भेजें',
  waiting_company: 'कंपनी के जवाब का इंतज़ार',
  write_to: 'आप {email} पर भी लिख सकते हैं।',
  kind_delete: 'मेरा डेटा मिटा दें', kind_export: 'मेरे डेटा की कॉपी भेजें', kind_correct: 'मेरी जानकारी ठीक करें', kind_reschedule: 'मेरा इंटरव्यू आगे-पीछे करें', kind_other: 'कुछ और',
  booked: 'आपका समय तय हो गया',
  see_you: '{when} को मिलते हैं।',
  join_from: 'उस समय इस लिंक से जुड़ें:',
  pick_time: 'समय चुनें',
  pick_time_for: '{title} के लिए समय चुनें',
  minutes: '{n} मिनट',
  your_zone: 'समय आपके डिवाइस के टाइम ज़ोन में हैं।',
  no_slots: 'दिए गए समय में से कोई भी अब खाली नहीं है। कृपया कंपनी से नए समय माँगें।',
  handed_in: 'जमा हो गया',
  thanks_in_touch: 'धन्यवाद। कंपनी आपसे संपर्क करेगी।',
  test: 'टेस्ट',
  test_for: '{company} के लिए {name}',
  questions_n: '{n} सवाल',
  minutes_from_start: ', शुरू करें दबाने के बाद {n} मिनट',
  start: 'शुरू करें',
  points: '({n} अंक)',
  your_answer: 'आपका जवाब',
  link: 'लिंक',
  other_site: 'इस टेस्ट का एक हिस्सा दूसरी साइट पर है:',
  hand_in: 'जमा करें',
  thank_you: 'धन्यवाद',
  reference: 'रेफ़रेंस',
  ref_done_already: 'इस रेफ़रेंस का जवाब पहले ही दिया जा चुका है।',
  ref_declined: 'आपने रेफ़रेंस देने से मना कर दिया।',
  ref_sent: 'आपके जवाब भेज दिए गए।',
  ref_for: '{name} के लिए रेफ़रेंस',
  ref_intro: '{company} {job} पद के लिए {name} पर विचार कर रही है, और {name} ने आपको रेफ़री बताया है।',
  ref_agree: 'मैं ये जवाब {company} के साथ साझा करने के लिए सहमत हूँ',
  send_answers: 'जवाब भेजें',
  ref_decline: 'मैं रेफ़रेंस नहीं देना चाहता/चाहती',
  offer_from: '{company} की ओर से आपका ऑफ़र',
  type_name: 'स्वीकार करने के लिए अपना पूरा नाम लिखें',
  note_optional: 'कंपनी के लिए संदेश (ज़रूरी नहीं)',
  accept_offer: 'ऑफ़र स्वीकार करें',
  decline: 'मना करें',
  offer_accepted: 'आपने यह ऑफ़र स्वीकार कर लिया। कंपनी आपसे संपर्क करेगी।',
  offer_declined: 'आपने यह ऑफ़र मना कर दिया।',
  offer_closed: 'यह ऑफ़र अब खुला नहीं है।',
  yes: 'हाँ', no: 'नहीं',
  other_jobs_ok: '{company} मुझे मेरे लायक दूसरी नौकरियों के बारे में ईमेल कर सकती है',
};

export const DICTS: Record<Lang, Dict> = { en, hi };
const KEY = 'manthanhr.lang';
const listeners = new Set<(l: Lang) => void>();

export function startLang(): Lang {
  const saved = localStorage.getItem(KEY);
  if (saved === 'en' || saved === 'hi') return saved;
  return (navigator.language || '').toLowerCase().startsWith('hi') ? 'hi' : 'en';
}

export function setLang(l: Lang) {
  localStorage.setItem(KEY, l);
  document.documentElement.lang = l;
  listeners.forEach((f) => f(l));
}

/** Fill {name}-style blanks. Values are put in as text, never as markup. */
export function translate(lang: Lang, key: string, vars: Record<string, string | number> = {}): string {
  const s = DICTS[lang][key] ?? DICTS.en[key] ?? key;
  return s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? String(vars[k]) : m));
}

export function useT() {
  const [lang, set] = useState<Lang>(startLang);
  useEffect(() => { listeners.add(set); document.documentElement.lang = lang; return () => { listeners.delete(set); }; }, [lang]);
  return { lang, t: (key: string, vars?: Record<string, string | number>) => translate(lang, key, vars) };
}

/** The language picker, shown only when there is more than one to pick. */
export function LangSwitch({ langs = ['en', 'hi'] as Lang[] }: { langs?: Lang[] }) {
  const { lang, t } = useT();
  const offered = langs.filter((l) => l in DICTS);
  if (offered.length < 2) return null;
  return (
    <select className="in" style={{ width: 'auto' }} aria-label={t('language')} value={lang} onChange={(e) => setLang(e.target.value as Lang)}>
      {offered.map((l) => <option key={l} value={l}>{LANG_NAMES[l]}</option>)}
    </select>
  );
}
