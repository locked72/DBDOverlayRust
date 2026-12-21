# DBD Overlay Suite — SWF Party Relay (Cloudflare Workers)

Минимальный бесплатный WebSocket Relay-сервер на базе **Cloudflare Workers + Durable Objects (Hibernatable WebSockets)** для подключения друзей по короткому 6-значному коду (`K7M9P2`) без Radmin VPN и проброса портов.

> **Совет:** если вы с друзьями уже используете Radmin VPN, Tailscale, ZeroTier или локальную сеть, Relay-сервер вообще не нужен — просто нажмите **«Создать комнату (Radmin / VPN / LAN)»** прямо в оверлее!

## Развёртывание за 1 минуту (бесплатный тариф Cloudflare)

1. Установите Node.js (если ещё не установлен) и войдите в бесплатный аккаунт Cloudflare:
   ```bash
   cd relay/cloudflare-worker
   npx wrangler login
   ```
2. Задеплойте Worker:
   ```bash
   npx wrangler deploy
   ```
3. Скопируйте выданный адрес вида `https://dbd-swf-relay.<ваш-логин>.workers.dev`, замените `https://` на `wss://` (либо вставьте как есть — оверлей сам переключит на `wss://`) и укажите его во вкладке **SWF Пати → Настройки подключения → Relay URL**.

## Как работает протокол
- Endpoint: `wss://<your-worker>/ws/<ROOM_CODE>` (4–12 латинских букв/цифр)
- Максимум 4 игрока на комнату
- В памяти Durable Object хранится только актуальный снимок текущей комнаты (`map`, `hex`, `perks`) и очищается автоматически, как только последний игрок выходит из комнаты
- Нулевое хранение персональных данных на диске
