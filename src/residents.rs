//! Жители: горожане в домах, мастерских, лавках, церквях, банях и казармах.
//!
//! Где кто живёт, задаёт уровень (`level::Layout::residents`, одинаково у сервера и клиента);
//! тело — невидимая коробка в коллизиях уровня. Днём жители живут по распорядку
//! (`daily_life.rs`, рисует и двигает их `life_client.rs`) и отвечают парой слов на «E».

use crate::level::{Resident, Role};
use crate::appearance::{Folk, Look, Shape};
use crate::rig::{Beard, Brows, FootGear, Hair, HeadGear, LegGear, NeedsRig, Outfit, Tunic};
use bevy::prelude::*;

pub struct ResidentsPlugin;

impl Plugin for ResidentsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ResidentAim::default())
            .insert_resource(Speech::default())
            .add_systems(Startup, setup_speech.after(crate::inventory_ui::setup_fonts))
            .add_systems(Update, (aim_resident, talk, update_speech).chain().after(crate::life_client::LifeSystems).before(crate::doors::DoorSystems));
    }
}

#[derive(Component)]
pub struct ResidentView {
    pub role: Role,
    pub index: usize,
}

/// На кого из жителей смотрит игрок (номер в списке уровня).
#[derive(Resource, Default)]
pub struct ResidentAim(pub Option<(usize, Role)>);

#[derive(Resource, Default)]
struct Speech {
    line: String,
    until: f32,
}

pub fn title(role: Role) -> &'static str {
    match role {
        Role::Householder => "Хозяин дома",
        Role::Housewife => "Хозяйка",
        Role::Servant => "Слуга",
        Role::Child => "Мальчишка",
        Role::Weaver => "Ткачиха",
        Role::Cook => "Кухарка",
        Role::Craftsman => "Ремесленник",
        Role::Shopkeeper => "Лавочник",
        Role::Priest => "Священник",
        Role::Monk => "Монах",
        Role::Physician => "Врач",
        Role::Patient => "Больной",
        Role::Scholar => "Грамматик",
        Role::Student => "Ученик",
        Role::Soldier => "Стратиот",
        Role::Officer => "Трибун",
        Role::Bather => "Банщик",
        Role::Sailor => "Моряк",
        Role::Noble => "Знатный ссыльный",
        Role::Farmer => "Земледелец",
        Role::Komes => "Комит Херсона",
        Role::Guardsman => "Щитоносец комита",
        Role::Secretary => "Секретарь комита",
    }
}

/// Что житель говорит (по очереди, чтобы не повторяться подряд).
fn lines(role: Role) -> &'static [&'static str] {
    match role {
        Role::Householder => &[
            "Входи, раз пришёл, только грязь с улицы не неси.",
            "Цистерна у нас своя, а за водой из водопровода очередь с рассвета.",
            "Опять пошлину на рыбу подняли. Чем кормить семью?",
            "Говорят, гунны снова у Боспора. Слава Богу, стены Зенон починил.",
        ],
        Role::Housewife | Role::Weaver => &[
            "Шерсть нынче дорогая, а лён привозной ещё дороже.",
            "Не трогай станок, нить порвёшь.",
            "Хлеб в печи, к вечеру будет.",
            "Мой опять в порту до ночи, амфоры таскает.",
        ],
        Role::Cook => &["Рыбный соус готовится месяц, а съедают за вечер.", "Отойди от очага, обожжёшься.", "Соли бы ещё мешок…"],
        Role::Servant => &["Хозяина нет, приходи позже.", "Мне не велено пускать чужих в кладовую."],
        Role::Child => &["А правда, что у готов мечи длиной с меня?", "Мама не велит со стражниками говорить."],
        Role::Craftsman => &[
            "Заказы беру, но плата вперёд.",
            "Хороший инструмент дороже серебра.",
            "Работы много, рук мало. Ученика бы толкового.",
        ],
        Role::Shopkeeper => &["Смотри, но руками не трогай.", "Цена твёрдая, торговаться иди к готам."],
        Role::Priest => &[
            "Мир тебе. Литургия на рассвете, не опаздывай.",
            "Епископ велел молиться за императора Анастасия.",
            "Болящих неси в ксенон, там помогут.",
        ],
        Role::Monk => &["Молчание — тоже молитва.", "Свечи и ладан даёт ризничий, не я."],
        Role::Physician => &[
            "Гален учит: прежде чем резать, подумай дважды.",
            "Рану промыть вином, засыпать квасцами, перевязать чистым льном.",
            "Хочешь учиться врачеванию — плати, и приходи с рассветом.",
        ],
        Role::Patient => &["Лихорадка третий день…", "Воды бы…"],
        Role::Scholar => &["Без грамоты и Диоскорида не прочесть.", "Свитки руками не мять!"],
        Role::Student => &["Учитель строгий, розгу не жалеет.", "Сегодня зубрим Гомера."],
        Role::Soldier => &["Проходи, не задерживайся.", "Жалованье опять задерживают.", "У ворот спокойно. Пока."],
        Role::Officer => &["Говори коротко, у меня смотр.", "Без пропуска в претории делать нечего."],
        Role::Bather => &["Кальдарий натоплен, но дрова на исходе.", "Плата — четыре медяка, полотенце своё."],
        Role::Sailor => &["Из Синопы шли, штормило так, что половину амфор побили.", "Ветер встанет — уходим в Константинополь."],
        Role::Noble => &[
            "В Константинополе меня помнят. Пока.",
            "Сюда ссылают тех, кого нельзя казнить.",
            "Местное вино пить можно, если разбавить морем.",
        ],
        Role::Farmer => &["Виноград в этом году хороший, лишь бы степняки не пожгли.", "За стенами страшно, а кормиться надо."],
        Role::Komes => &[
            "Приём — с утра до полудня, в зале. Там и говори.",
            "Херсон стоит на краю ойкумены. Пока стоят стены — стоит и закон.",
        ],
        Role::Guardsman => &[
            "Руки держи на виду. Перед тобой начальник Херсона.",
            "Комит принимает с утра до полудня. Жди своей очереди.",
            "Ближе не подходи без дозволения.",
            "Дозволение говорить даёт комит, не я.",
        ],
        Role::Secretary => &[
            "Прошение — по форме: имя, отчество, дело. Без печати не приму.",
            "Комит принимает с утра до полудня, а пишу я до вечера.",
            "Чернила кончаются, а жалоб всё больше. Таможня, земля, долги…",
            "Приговор записан — значит, исполнен. Так у нас заведено.",
        ],
    }
}

/// Облик по роли. Детей потом уменьшаем масштабом.
pub fn outfit(role: Role, seed: u64) -> Outfit {
    let h = |k: u64| ((seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(k * 7919) >> 40) % 1000) as f32 / 1000.0;
    // Город многолюдный: кроме ромеев — готы из предместий и заморские моряки и купцы.
    let folk = match role {
        Role::Sailor if h(5) < 0.55 => Folk::Overseas,
        Role::Farmer | Role::Servant if h(5) < 0.4 => Folk::Goths,
        Role::Householder | Role::Craftsman | Role::Shopkeeper if h(5) < 0.12 => Folk::Overseas,
        Role::Householder | Role::Craftsman if h(5) < 0.22 => Folk::Goths,
        _ => Folk::Romaioi,
    };
    let look_seed = seed.wrapping_mul(2_654_435_761) ^ 0x51;
    let base = Outfit::for_actor(crate::protocol::ActorKind::Player, look_seed).with_look(Look::random(look_seed, folk));
    // Некрашеная шерсть и лён (бурая, серая, почти чёрная, сурая) и дешёвая крашенина орехом
    // или мареной; крашеное ярко — у богатых и клира. Светло-бежевой, как кожа, не берём: при
    // свете факела такая туника сливалась с телом, и человек казался голым по пояс.
    let wool = {
        let [r, g, b] = [[0.40, 0.32, 0.24], [0.47, 0.46, 0.43], [0.26, 0.22, 0.19], [0.58, 0.56, 0.51], [0.40, 0.27, 0.19]][(h(1) * 5.0) as usize % 5];
        let k = 0.9 + 0.2 * h(7);
        Color::srgb(r * k, g * k, b * k)
    };
    let dyed = [Color::srgb(0.45, 0.15, 0.12), Color::srgb(0.2, 0.28, 0.45), Color::srgb(0.32, 0.4, 0.22), Color::srgb(0.6, 0.48, 0.2)][(h(2) * 4.0) as usize % 4];
    let plain = Outfit { head: HeadGear::Bare, tunic: Tunic::Byzantine, legs: LegGear::Wrapped, feet: FootGear::Shoes, tunic_color: wool, ..base };
    match role {
        // Риг пока один на всех: женщин отличают длинные волосы, бритое лицо и крашеная туника.
        Role::Housewife | Role::Weaver | Role::Cook => Outfit {
            hair: if h(8) < 0.35 { Hair::Braid } else { Hair::Long },
            beard: Beard::None,
            brows: [Brows::Thin, Brows::Arched, Brows::Natural][(h(9) * 3.0) as usize % 3],
            tunic_color: dyed,
            // Мягкие черты, тоньше кость. Нижние пределы — чтобы подбородок не уходил в шею.
            shape: Shape {
                rugged: -0.3,
                longnose: (plain.shape.longnose - 0.3).clamp(-0.6, 0.0),
                square: (plain.shape.square - 0.4).clamp(-0.8, -0.4),
                brow: 0.0,
                heavy: plain.shape.heavy * 0.5,
                ..plain.shape
            },
            ..plain
        },
        Role::Child => Outfit {
            beard: Beard::None,
            hair: if matches!(plain.hair, Hair::Balding | Hair::Tonsure) { Hair::Short } else { plain.hair },
            shape: Shape { heavy: 0.0, aged: 0.0, brow: plain.shape.brow * 0.3, ..plain.shape },
            ..plain
        },
        // Ученики — юноши: в лучшем случае пушок над губой.
        Role::Student => Outfit { beard: if h(6) < 0.3 { Beard::Moustache } else { Beard::None }, hair: Hair::Short, ..plain },
        // Клир по обычаю носит бороду и длинные волосы.
        Role::Priest => Outfit { beard: if h(6) < 0.5 { Beard::Long } else { Beard::Full }, hair: Hair::Long, tunic_color: Color::srgb(0.85, 0.82, 0.74), ..plain },
        // Монахи: борода и тонзура (выбритая макушка).
        Role::Monk => Outfit { beard: if h(6) < 0.4 { Beard::Long } else { Beard::Full }, hair: Hair::Tonsure, tunic_color: Color::srgb(0.16, 0.13, 0.12), ..plain },
        // Учёные и врачи — люди в летах, по-философски бородатые: окладистая, длинная, клином.
        Role::Physician | Role::Scholar => Outfit {
            beard: [Beard::Full, Beard::Full, Beard::Long, Beard::Pointed, Beard::Short][(h(6) * 5.0) as usize % 5],
            tunic_color: Color::srgb(0.78, 0.74, 0.62),
            ..plain
        },
        // Знать бреется по столичной моде (как Анастасий на солидах) или носит холёную бородку.
        Role::Noble => Outfit {
            beard: [Beard::None, Beard::None, Beard::None, Beard::Short, Beard::Goatee, Beard::Pointed][(h(6) * 6.0) as usize % 6],
            tunic_color: dyed,
            feet: FootGear::Boots,
            legs: LegGear::Trousers,
            ..plain
        },
        // Гарнизон в туниках, крашенных мареной: и днём, и при факеле видно, что одет.
        Role::Soldier => Outfit { head: HeadGear::Spangenhelm, legs: LegGear::Trousers, feet: FootGear::Boots, tunic_color: Color::srgb(0.46, 0.2, 0.14), ..plain },
        Role::Officer => Outfit { legs: LegGear::Trousers, feet: FootGear::Boots, tunic_color: Color::srgb(0.55, 0.12, 0.1), ..plain },
        Role::Komes => komes_outfit(),
        // Щитоносцы: гребенчатый шлем, кольчуга, туника, крашенная мареной, сапоги.
        Role::Guardsman => Outfit {
            head: HeadGear::Ridge,
            armor: crate::rig::BodyArmor::Mail,
            legs: LegGear::Trousers,
            feet: FootGear::Boots,
            tunic_color: Color::srgb(0.62, 0.17, 0.13),
            trousers: Color::srgb(0.34, 0.3, 0.26),
            beard: if h(6) < 0.5 { Beard::Short } else { Beard::Stubble },
            ..plain
        },
        // Секретарь — грамотный чиновник: светлая туника с синими клавами, бородка.
        Role::Secretary => Outfit { tunic_color: Color::srgb(0.86, 0.84, 0.8), beard: if h(6) < 0.6 { Beard::Short } else { Beard::Goatee }, hair: Hair::Short, ..plain },
        Role::Sailor => Outfit { head: HeadGear::FeltCap, legs: LegGear::Trousers, ..plain },
        Role::Farmer => Outfit { head: HeadGear::FeltCap, ..plain },
        _ => plain,
    }
}

/// Облик комита (один на город, поэтому не случайный): человек в летах, коротко стриженный,
/// с холёной бородкой по моде двора Анастасия; белая туника с золотыми сегментами, белая
/// хламида с пурпурным таблионом на золотой фибуле, светлые чулки и красные кампагии.
pub fn komes_outfit() -> Outfit {
    let base = Outfit::for_actor(crate::protocol::ActorKind::Player, 0x6B0E).with_look(Look::random(0x6B0E_5135, Folk::Romaioi));
    Outfit {
        head: HeadGear::Bare,
        tunic: Tunic::Court,
        armor: crate::rig::BodyArmor::None,
        legs: LegGear::Trousers,
        feet: FootGear::Shoes,
        hair: Hair::Short,
        beard: Beard::Short,
        tunic_color: Color::WHITE,
        trousers: Color::srgb(0.9, 0.87, 0.8),
        hair_color: Color::srgb(0.42, 0.4, 0.38),
        skin: Color::srgb(0.92, 0.88, 0.85),
        shape: Shape { aged: 0.55, heavy: 0.25, thin: 0.0, brow: 0.25, square: 0.3, ..base.shape },
        ..base
    }
}

/// Кем служит житель с этим номером (по раскладке уровня).
pub fn role_of(i: usize) -> Option<Role> {
    crate::level::shared().residents.get(i).map(|r| r.role)
}

/// Клиент: ставит жителей (вызывается при постройке уровня).
pub fn spawn_residents(commands: &mut Commands, residents: &[Resident]) {
    for (i, r) in residents.iter().enumerate() {
        let scale = if r.role == Role::Child { 0.72 } else { 1.0 };
        commands
            .spawn((
                ResidentView { role: r.role, index: i },
                Transform::from_translation(r.pos).with_rotation(Quat::from_rotation_y(r.yaw)).with_scale(Vec3::splat(scale)),
                Visibility::default(),
            ))
            .with_children(|p| {
                let look = outfit(r.role, i as u64 + 17);
                // Двор комита одет по должности (court_look.rs).
                let look = crate::court::of_home(r.pos).map_or(look, |c| crate::court_look::outfit(c, look));
                p.spawn((NeedsRig(look), Transform::default(), Visibility::default()));
            });
    }
}

fn aim_resident(
    mut aim: ResMut<ResidentAim>,
    loot: Res<crate::loot_client::LootState>,
    trade: Res<crate::trade_client::TradeState>,
    camera: Query<&GlobalTransform, With<crate::player::PlayerCamera>>,
    people: Query<(&ResidentView, &Transform), Without<crate::civil_client::Fallen>>,
) {
    aim.0 = None;
    if loot.ui_open || loot.target.is_some() || trade.window_open() || trade.aim.is_some() {
        return;
    }
    let Ok(cam) = camera.single() else { return };
    let (origin, dir) = (cam.translation(), cam.forward().as_vec3());
    let mut best: Option<(f32, usize, Role)> = None;
    for (r, t) in &people {
        let to = t.translation + Vec3::Y * 1.1 * t.scale.y - origin;
        let along = to.dot(dir);
        if !(0.0..=3.0).contains(&along) || (to - dir * along).length() > 0.45 {
            continue;
        }
        if best.is_none_or(|(d, _, _)| along < d) {
            best = Some((along, r.index, r.role));
        }
    }
    aim.0 = best.map(|(_, i, r)| (i, r));
}

#[allow(clippy::too_many_arguments)]
fn talk(
    keys: Res<ButtonInput<KeyCode>>,
    aim: Res<ResidentAim>,
    loot: Res<crate::loot_client::LootState>,
    time: Res<Time>,
    acts: Res<crate::life_client::LiveActs>,
    clock: Res<crate::world_clock::WorldClock>,
    mut speech: ResMut<Speech>,
    mut said: Local<u32>,
    lore: Option<Res<crate::lore_client::LoreView>>,
    mut school: Option<ResMut<crate::school_client::SchoolUi>>,
    mut law: Option<ResMut<crate::civil_client::LawUi>>,
    mut library: Option<ResMut<crate::library_client::LibraryUi>>,
    mut court: Option<ResMut<crate::court_ui::CourtUi>>,
) {
    if loot.ui_open || !keys.just_pressed(KeyCode::KeyE) || school.as_ref().is_some_and(|s| s.open()) || law.as_ref().is_some_and(|l| l.open()) || library.as_ref().is_some_and(|l| l.open()) || court.as_ref().is_some_and(|c| c.open()) {
        return;
    }
    let Some((i, role)) = aim.0 else { return };
    // Комит: окно приёма (если он вообще может говорить — не спит и не на молитве).
    if role == Role::Komes
        && let Some(law) = law.as_mut()
        && crate::komes::can_talk(acts.0.get(i).copied().unwrap_or(crate::daily_life::Act::Idle))
    {
        law.open_audience(i);
        return;
    }
    // Двор комита (семья, хартуларий, сакелларий, трибун, препозит, стража, гости): окно
    // разговора (court_ui.rs). Спящего и испуганного не расспросишь.
    let act = acts.0.get(i).copied().unwrap_or(crate::daily_life::Act::Idle);
    if let Some(court) = court.as_mut()
        && let Some(c) = crate::court::of_resident(i)
        && c != crate::court::Courtier::Comes
        && !matches!(act, crate::daily_life::Act::Sleep | crate::daily_life::Act::Away | crate::daily_life::Act::Cower)
    {
        court.begin(c, i, crate::court::Ctx { hour: clock.hour(), day: clock.day(), met: 0, act, rain: clock.rain() > 0.2 });
        return;
    }
    // Служители городской библиотеки: окно разговора (library_client.rs).
    if let Some(lib) = library.as_mut() {
        let act = acts.0.get(i).copied();
        let ctx = crate::library_talk::Ctx { hour: clock.hour(), literate: false, asleep: act == Some(crate::daily_life::Act::Sleep), busy: act.is_some_and(|a| a != crate::daily_life::Act::Idle), ..Default::default() };
        if lib.talk_to(i, ctx) {
            return;
        }
    }
    // Учитель школы: окно с предметами (там же он скажет, если сейчас не учит).
    if let (Some(id), Some(school)) = (lore.as_ref().and_then(|l| l.master_of_resident(i)), school.as_mut()) {
        school.show(id);
        return;
    }
    *said += 1;
    let who = name_of(i, role);
    speech.line = match busy_line(act, clock.night(), *said as usize + i) {
        Some(l) if l.starts_with('(') => format!("{who}: {l}"),
        Some(l) => format!("{who}: «{l}»"),
        None => {
            let l = lines(role);
            format!("{who}: «{}»", l[(i + *said as usize) % l.len()])
        }
    };
    speech.until = time.elapsed_secs() + 5.0;
}

/// Как назвать жителя: человека двора комита — по имени и должности, остальных — по роли.
pub fn name_of(i: usize, role: Role) -> String {
    crate::court::of_resident(i).map_or_else(|| title(role).to_string(), |c| c.label())
}

/// Что отвечает занятый человек (спящий, молящийся, испуганный…); `None` — обычная речь.
fn busy_line(act: crate::daily_life::Act, night: bool, k: usize) -> Option<&'static str> {
    use crate::daily_life::Act::*;
    let pick = |l: &'static [&'static str]| Some(l[k % l.len()]);
    match act {
        Sleep => pick(&["(спит и что-то бормочет во сне)", "(храпит)", "Ммм… кто здесь? Ночь же… (переворачивается на другой бок)"]),
        Lie => pick(&["(тяжело дышит) Воды бы…", "Лекарь сказал лежать…"]),
        Pray | Preach => pick(&["(шепчет молитву и не отвечает)", "Не мешай, сын мой, идёт служба."]),
        Cower => pick(&["Не трогай меня! Я ничего не видел!", "Стража! Помогите!"]),
        Hammer => pick(&["Отойди, искры летят!", "Железо остывает, говори быстрей."]),
        Stoke | Quench => pick(&["Погоди, железо в горне — упущу жар, начинай сначала.", "Не стой под руками, клещи горячие!"]),
        Fetch => pick(&["Сейчас, только найду… куда ж я его положил.", "Говори, я слушаю, руки заняты."]),
        Fish => pick(&["Тише, рыбу распугаешь.", "Клюёт сегодня плохо."]),
        Carry => pick(&["Посторонись, амфора тяжёлая!", "Некогда, груз ждут в хорреях."]),
        Drink => pick(&["Выпей с нами! Вино с Боспора, разбавленное как положено.", "Хозяин, ещё кувшин!"]),
        Eat => pick(&["Садись, раздели хлеб.", "Не мешай человеку обедать."]),
        Guard if night => pick(&["Ночью по городу не шатайся.", "Проходи. Ворота до рассвета закрыты."]),
        Talk => pick(&["Мы тут о своём… Тебе чего?", "А ты что думаешь, путник?"]),
        _ => None,
    }
}

/// Кто учит (учитель-житель).
fn l_master(lore: Option<&crate::lore_client::LoreView>, id: u32) -> Option<crate::lore::Teacher> {
    lore?.master(id).map(|m| m.teacher)
}

#[derive(Component)]
struct SpeechText;

fn setup_speech(mut commands: Commands, fonts: Res<crate::inventory_ui::UiFonts>) {
    commands
        .spawn(Node { position_type: PositionType::Absolute, width: percent(100), top: percent(60), justify_content: JustifyContent::Center, ..default() })
        .with_children(|p| {
            crate::ui_theme::theme().plaque(p).with_children(|p| {
                p.spawn((
                    SpeechText,
                    Text::new(""),
                    TextFont {
                        font: fonts.regular.clone().into(),
                        font_size: bevy::text::FontSize::Px(19.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.95, 0.9, 0.78)),
                    TextLayout::justify(Justify::Center),
                    TextShadow::default(),
                    crate::ui_theme::Plaque,
                ));
            });
        });
}

fn update_speech(
    time: Res<Time>,
    aim: Res<ResidentAim>,
    speech: Res<Speech>,
    acts: Res<crate::life_client::LiveActs>,
    lore: Option<Res<crate::lore_client::LoreView>>,
    school: Option<Res<crate::school_client::SchoolUi>>,
    mut library: Option<ResMut<crate::library_client::LibraryUi>>,
    court: Option<Res<crate::court_ui::CourtUi>>,
    mut text: Single<&mut Text, With<SpeechText>>,
) {
    let library_line = aim.0.and_then(|(i, _)| library.as_mut().and_then(|l| l.prompt_for(i)));
    let teacher = aim.0.and_then(|(i, _)| lore.as_ref().and_then(|l| l.master_of_resident(i)).and_then(|id| l_master(lore.as_deref(), id)));
    let line = if time.elapsed_secs() < speech.until {
        speech.line.clone()
    } else if school.is_some_and(|s| s.open()) || library.as_ref().is_some_and(|l| l.open()) || court.is_some_and(|c| c.open()) {
        String::new()
    } else if let Some(l) = library_line {
        l
    } else if let (Some((i, _)), Some(t)) = (aim.0, teacher) {
        let busy = acts.0.get(i).filter(|a| **a != crate::daily_life::Act::Idle).map(|a| format!(" ({})", a.name())).unwrap_or_default();
        format!("{}{busy}\n[E] Учиться: азбука, чтение, письмо, счёт", crate::school::tutor_title(t))
    } else if let Some((i, role)) = aim.0 {
        // Видно, чем человек занят: «Ремесленник (куёт)».
        match acts.0.get(i) {
            Some(a) if *a != crate::daily_life::Act::Idle => format!("[E] Поговорить: {} ({})", name_of(i, role), a.name()),
            _ => format!("[E] Поговорить: {}", name_of(i, role)),
        }
    } else {
        String::new()
    };
    if text.0 != line {
        text.0 = line;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_speaks() {
        for r in crate::level::layout().residents {
            assert!(!lines(r.role).is_empty());
        }
    }
}
