<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../docs/images/hero-fr-dark.png">
  <img alt="Runewatt : la domotique, bien isolée. Compatible avec l’API de Home Assistant, chaque intégration tourne dans un plugin WebAssembly signé." src="../../docs/images/hero-fr-light.png" width="100%">
</picture>

[English](../../README.md) · **Français**

[![CI](https://github.com/Runewatt/Runewatt/actions/workflows/ci.yml/badge.svg)](https://github.com/Runewatt/Runewatt/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/Runewatt/Runewatt?label=version)](https://github.com/Runewatt/Runewatt/releases/latest)
[![Docker](https://img.shields.io/badge/docker-ghcr.io%2Frunewatt%2Frunewatt-2496ED?logo=docker&logoColor=white)](../../docs/docker.md)
[![Licence : MIT-0](https://img.shields.io/badge/licence-MIT--0-blue)](../../LICENSE)

[Démarrage rapide](#démarrage-rapide) · [Fonctionnalités](#ce-que-vous-y-gagnez) · [Intégrations](#intégrations) · [Sécurité](../../docs/security.md) · [Écrire un plugin](../../docs/plugins.md#author-workflow) · [Feuille de route](../../STATUS.md)

</div>

---

Votre maison connectée commande les serrures de vos portes, les caméras de vos pièces et
l’alarme de toute la maison. Pourtant, la plupart des plateformes domotiques laissent n’importe
quelle intégration installée faire *n’importe quoi* : lire vos fichiers, joindre tout votre
réseau, voir tous vos secrets, et faire tomber tout le système au moindre plantage.

**Pas Runewatt.** Chaque intégration tourne dans son propre bac à sable WebAssembly : pas de
fichiers, pas de réseau, aucun accès au reste de la maison, sauf ce que vous avez accepté à
l’installation. Et comme Runewatt parle l’API de Home Assistant, les tableaux de bord, applis,
bibliothèques et flux Node-RED que vous utilisez déjà continuent de fonctionner.

## Ce que vous y gagnez

### 🛡️ Des intégrations qui ne font que ce que vous avez permis

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/images/install-dark.png"><img align="right" width="34%" alt="La fiche d’installation d’un plugin, qui liste chaque permission demandée avec son niveau de risque et sa justification" src="../../docs/images/install-light.png"></picture>

Avant d’installer un plugin, vous voyez exactement ce qu’il demande, en clair : quels appareils
il peut voir, ce qu’il peut commander, quels sites il peut joindre, et pourquoi il dit en avoir
besoin. Les demandes à risque sont signalées. Serrures, alarmes et caméras sont marquées
sensibles et demandent votre accord explicite.

Les plugins sont des paquets signés. Les builds vérifiés renvoient directement au commit source
et au journal de transparence public : vous savez qui a construit ce qui tourne chez vous. Une
mise à jour qui demande *plus* d’accès s’arrête et vous redemande votre accord.

<br clear="right">

### 🧯 Un plugin défaillant ne fait pas tomber la maison

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/images/plugins-dark.png"><img align="right" width="44%" alt="La page des plugins : deux plugins en marche avec leur processeur et leur mémoire en direct, un planté avec un message clair et un bouton de redémarrage" src="../../docs/images/plugins-light.png"></picture>

Un plugin qui boucle à l’infini, fuit de la mémoire ou plante est arrêté et relancé tout seul.
Vos lumières, serrures et automatisations continuent comme si de rien n’était. Chaque plugin
affiche en direct son usage du processeur et de la mémoire face à une limite stricte, et quand
quelque chose cloche, le message vous dit quoi faire.

<br clear="right">

### 🏠 Compatible avec ce que vous avez déjà

Runewatt parle les API REST et WebSocket de Home Assistant : les tableaux de bord, bibliothèques
clientes et Node-RED existants s’y connectent tels quels.

Vous utilisez déjà Home Assistant ? Activez le **mode passerelle** : Runewatt reflète toute votre
installation et la pilote à travers Home Assistant. Migrez une pièce, un appareil ou une
automatisation à la fois, à votre rythme ([le mode passerelle en détail](../../docs/ha-bridge.md), en
anglais).

### 🎨 Un tableau de bord qu’on a envie d’afficher au mur

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../docs/images/overview-dark.png">
    <img alt="Le tableau de bord Vue d’ensemble : l’heure, la météo, la consommation, les pièces et leurs lumières allumées, un clavier d’alarme, les portes et serrures, et l’activité récente" src="../../docs/images/overview-light.png" width="100%">
  </picture>
</p>

Les lumières allumées brillent de leur propre couleur, et tout ce qui est éteint reste discret.
La maison se résume en une phrase (« 4 lumières sont allumées dans 3 pièces. La porte d’entrée
est verrouillée. »), et chaque morceau de phrase agit quand on le touche. Créez vos propres
tableaux de bord par glisser-déposer, choisissez parmi 17 thèmes intégrés (tous conformes WCAG
AA) ou installez des packs de thèmes, qui changent l’apparence mais ne peuvent jamais exécuter
de code. Sur téléphone, sur une tablette murale ou sur ordinateur.

### ⚡ Des automatisations vérifiées avant de s’exécuter

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/images/automation-dark.png"><img align="right" width="44%" alt="L’éditeur d’automatisations : déclencheurs, conditions et actions en phrases simples, avec un panneau de vérification qui liste les permissions nécessaires" src="../../docs/images/automation-light.png"></picture>

Les automatisations se lisent comme des phrases (« Au coucher du soleil, allumer la lumière du
perron ») et sont vérifiées à l’enregistrement. Runewatt signale les problèmes avant qu’ils ne
surviennent, calcule le strict minimum d’accès dont chacune a besoin, et vous laisse l’essayer
sur l’état actuel de la maison, ou la rejouer sur la dernière semaine d’historique, sans toucher
à un seul appareil. Chaque exécution laisse une trace consultable pas à pas. Elles utilisent la
syntaxe de Home Assistant : les vôtres sont reprises, et ce qui ne l’est pas est signalé, jamais
ignoré en silence.

<br clear="right">

### 📹 Caméras et énergie intégrées

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/images/energy-dark.png"><img align="right" width="44%" alt="La page Énergie : la consommation du réseau, le solaire et la réinjection d’une journée heure par heure, et ce que chaque appareil a consommé" src="../../docs/images/energy-light.png"></picture>

La vidéo en direct des caméras RTSP et ONVIF se lit dans le navigateur en WebRTC : le H.264 ou
le H.265 de la caméra est relayé tel quel, sans transcodage ni serveur supplémentaire, avec une
seule connexion à la caméra quel que soit le nombre de spectateurs ([caméras](../../docs/cameras.md),
en anglais). Les caméras ONVIF sont trouvées toutes seules sur le réseau, et leurs alertes de
mouvement, de personnes et de sabotage deviennent des capteurs.

La page **Énergie** montre ce qui vient du réseau et du soleil, ce qui y repart, ce que chaque
appareil a consommé, le gaz, l’eau et le coût, par heure, par jour ou par mois, avec les
réglages de Home Assistant ([énergie](../../docs/energy.md), en anglais). Les onduleurs solaires,
batteries et compteurs qui parlent SunSpec apparaissent sans autre réglage que leur adresse.

<br clear="right">

### 📱 Une application sur votre téléphone, sans magasin d’applications

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/images/phone-dark.png"><img align="right" width="24%" alt="Le tableau de bord Overview sur un téléphone" src="../../docs/images/phone-light.png"></picture>

Ajoutez l’application web à l’écran d’accueil de votre téléphone et c’est une application :
sans magasin d’applications, sans compte chez qui que ce soit, avec les notifications de vos
automatisations ([notifications](../../docs/notifications.md), en anglais). Hors de chez vous, elle
rejoint la maison par Tailscale, Cloudflare Tunnel ou Pangolin, sans abonnement ni relais tenu
par quelqu’un d’autre ([accès à distance](../../docs/remote-access.md), en anglais). Les applis
mobiles de Home Assistant fonctionnent aussi ([applis mobiles](../../docs/mobile-app.md), en anglais).

<br clear="right">

### 🤖 Prêt à confier à un agent IA

Donnez à un assistant IA un jeton limité aux seules pièces et appareils qu’il doit voir, et
connectez-le via le [serveur MCP](../../docs/api.md) intégré. Consulter et modifier sont deux outils
distincts : votre client peut laisser l’agent regarder librement, mais vous demander avant
d’agir. Tout ce que fait un agent lui est attribué dans le journal d’activité, et révoquer son
jeton le coupe en quelques secondes.

### 🧩 Écrivez vos plugins dans le langage de votre choix

Les plugins sont des composants WebAssembly construits sur un contrat versionné et figé : une
mise à jour de Runewatt ne peut pas les casser en douce. Écrivez-les en Rust, Go, JavaScript,
Python, C# ou C. En Rust, un plugin tient en quelques lignes :

```rust
use runewatt_plugin_sdk::prelude::*;

struct Hello { sensor: Entity }

impl Plugin for Hello {
    fn init(_config: Config) -> Result<Self> {
        let sensor = Entity::register(EntityDescription::new("sensor", "greeting").name("Greeting"), "hello", json!({}))?;
        timers::every("refresh", Duration::from_secs(60))?;
        Ok(Hello { sensor })
    }
    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.sensor.set("still here", json!({}))
    }
}

export_plugin!(Hello);
```

La publication passe par une GitHub Action : après une demande de référencement unique, il
suffit de créer un tag pour construire, signer avec la provenance du build et publier une
nouvelle version ([guide de l’auteur](../../docs/plugins.md#author-workflow),
[publication](../../docs/distribution.md), en anglais).

## Intégrations

Runewatt est livré avec des plugins pour :

| | |
|---|---|
| **Éclairage et stores** | Philips Hue, Lutron Caséta, Hunter Douglas PowerView, LIFX, WiZ, Govee, Yeelight, Nanoleaf, WLED, Shelly, Tuya |
| **Climat, air et énergie** | ecobee, Jandy iAqualink, Awair, Samsung SmartThings, [voitures Tesla](../../plugins/tesla/README.md), solaire et batteries Enphase, SolarEdge et Tesla Powerwall, autres onduleurs, batteries et compteurs en Modbus et SunSpec, prévisions solaires (Forecast.Solar) |
| **Divertissement** | Sonos, Google Cast (Chromecast, enceintes Nest, téléviseurs Cast), Spotify (Spotify Connect), Apple TV, serveurs musicaux Subsonic (Navidrome, Gonic, Airsonic-Advanced, Ampache), Samsung TV, LG webOS, Sony BRAVIA, Roku, Denon HEOS, Yamaha MusicCast, projecteurs JVC, SofaBaton X2 |
| **Caméras et sécurité** | Caméras ONVIF et RTSP, portes de garage via ratgdo, serrures connectées et Openers Nuki, serrures August et Yale Access, serrures Schlage Encode |
| **Robots aspirateurs** | Roborock, iRobot Roomba et Braava |
| **Standards et passerelles** | Matter / Thread, accessoires HomeKit, Z-Wave (Z-Wave JS), Zigbee (Zigbee2MQTT), MQTT, ESPHome, KNX, BACnet |
| **Bluetooth** | Capteurs BTHome, Xiaomi, Qingping, Govee, Inkbird, ThermoBeacon et SensorPush, SwitchBot, sur l’adaptateur du serveur ou via des proxys ESPHome |

Runewatt peut aussi apparaître dans **Maison d’Apple** comme passerelle HomeKit. L’état de chaque
intégration est dans [docs/integrations.md](../../docs/integrations.md) (en anglais).

## Démarrage rapide

Runewatt tourne partout où tourne Docker, en amd64 comme en arm64. Enregistrez ceci sous
`compose.yaml` :

```yaml
# compose.yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    container_name: runewatt
    restart: unless-stopped
    network_mode: host
    environment:
      - PUID=1000
      - PGID=1000
      - TZ=Europe/Paris
      - RUNEWATT_BIND=0.0.0.0:9288  # le port (le réseau hôte ignore ports:)
    volumes:
      - ./config:/config
```

```sh
docker compose up -d
docker compose logs runewatt   # affiche votre jeton d’accès propriétaire au premier démarrage
```

Tout ce que Runewatt conserve va dans `./config`, et le serveur tourne sous `PUID`:`PGID`
(`id -u` et `id -g` vous donnent les vôtres), jamais en root. `TZ` est le fuseau horaire de la
maison au premier démarrage, et `RUNEWATT_BIND` l’adresse et le port d’écoute.

Ouvrez <http://localhost:9288>, choisissez **Use an access token instead**, collez le jeton, et c’est parti.
Donnez-vous un nom d’utilisateur et un mot de passe dans **Settings → Accounts**, et ajoutez les
personnes qui vivent avec vous. Rendez-vous dans
**Plugins → Parcourir** pour ajouter votre première intégration
([guide Docker](../../docs/docker.md), [sans Docker, en service systemd](../../docs/systemd.md), [installation sur votre réseau](../../docs/lan-deployment.md), [une adresse https avec Tailscale, Cloudflare Tunnel ou Pangolin](../../docs/remote-access.md), en anglais). Avec une adresse https, installez-la sur l’écran d’accueil de votre téléphone depuis **Settings → This device** : elle s’installe comme une application, sans boutique d’applications, et reçoit les [notifications](../../docs/notifications.md) de vos automatisations (en anglais).

**Juste pour voir ?** [Explorez la maison de démonstration](https://runewatt.github.io/Runewatt/) :
la vraie application web, entièrement interactive, qui tourne dans votre navigateur sans
serveur. Elle n’existe que là : l’application que vous installez est pour votre propre maison.

## Conçu pour mériter votre confiance

La sécurité ne s’ajoute pas à la fin. Runewatt a été construit dans l’autre sens :

- **Des audits indépendants.** Chaque version jusqu’ici a fait l’objet d’un audit de sécurité
  indépendant, avec de vraies attaques en preuve de concept. Chaque faille est corrigée et le
  reste grâce à un test de non-régression ([les audits](../../docs/reviews/)).
- **Rien par défaut.** Un plugin démarre sans fichiers, sans environnement, sans réseau et sans
  accès à la maison au-delà de ses propres appareils. Tout le reste exige une raison déclarée et
  votre accord.
- **Tout est borné.** Processeur, mémoire, stockage, événements, historique et réponses réseau
  ont des limites strictes par plugin : un plugin déréglé ne peut pas épuiser votre serveur.
- **Un serveur verrouillé.** Il n’écoute que sur votre propre machine tant que vous ne dites pas
  le contraire, chaque appel d’API exige un jeton, et chaque jeton peut être limité à son usage.

Le modèle complet est dans [docs/security.md](../../docs/security.md) (en anglais).

## Où en est-on

Runewatt est jeune et avance vite. La **v0.4** est sortie : trois revues de sécurité
indépendantes (le système de plugins, les comptes et les accès réseau, les services de données
et les radios), et chaque problème trouvé est corrigé ou accepté
([le bilan](../reviews/v0.4-review.md), en anglais). Avant elle, la v0.3 a apporté une version
corrective pour chaque nouveauté : une carte, les tags NFC, le partage vers la maison depuis
d’autres applis, l’option de faire tourner les plugins dans un processus séparé et verrouillé
sous Linux (expérimentale), les caméras en WebRTC et ONVIF, les standards du bâtiment et de
l’énergie (KNX, BACnet, Modbus et SunSpec), les comptes avec passkeys, une application
installable avec notifications, des sauvegardes à restaurer depuis l’application web et un import
depuis Home Assistant. Ensuite : les cartes de code, des cartes de tableau de bord qu’on écrit
soi-même, exécutées dans un bac à sable. Voir [STATUS.md](../../STATUS.md) pour ce qui est fait
et ce qui vient (en anglais).

## Contribuer

Compilation depuis les sources, organisation du dépôt et suites de tests :
[docs/development.md](../../docs/development.md) (en anglais). Rapports de bugs, plugins et pull
requests sont les bienvenus.

## Licence

[MIT-0](../../LICENSE) : utilisez-le pour ce que vous voulez, sans obligation de mention.
