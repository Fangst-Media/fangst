//! Backoff for password attempts, per client address and per account name, and for API keys and
//! session tokens that match nothing, per client address.
//!
//! An attempt counts as failed the moment it starts and is forgiven when it succeeds, so firing
//! many attempts in parallel gets no more guesses than sending them one by one.
//!
//! The per-address limit refuses a client for a while (429). It can't stop someone who owns many
//! addresses, such as an IPv6 /48 with 65,536 /64 buckets, so each account name also has a guess
//! budget. Past it, attempts against that name are checked one growing hold apart; when the next
//! free check is further out than the longest hold, the attempt is refused (429) without being
//! counted. That caps guesses at one account at one per hold, however many addresses send them.
//! Addresses that signed in to the account before are exempt, so its owner still gets in while
//! someone else is guessing.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginLimits {
    /// Failed attempts from one client allowed before the first wait.
    pub free_attempts: u32,
    /// The first wait; each further failure doubles it.
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// A client or account with no failures for this long starts over.
    pub forget_after: Duration,
    /// Upper bound on clients, and separately on account names, remembered at once, so a flood
    /// of addresses or made-up names can't exhaust memory.
    pub max_clients: usize,
    /// Failed attempts against one account name, from anywhere, before attempts are held.
    pub account_free_attempts: u32,
    /// The first hold; each further failure doubles it.
    pub account_base_delay: Duration,
    /// The longest any attempt is held; attempts that would wait longer are refused.
    pub account_max_delay: Duration,
}

impl From<&fangst_core::defaults::Auth> for LoginLimits {
    fn from(d: &fangst_core::defaults::Auth) -> Self {
        Self {
            free_attempts: d.login_free_attempts,
            base_delay: Duration::from_secs(d.login_base_delay_secs),
            max_delay: Duration::from_secs(d.login_max_delay_secs),
            forget_after: Duration::from_secs(d.login_forget_after_secs),
            max_clients: d.login_max_tracked,
            account_free_attempts: d.account_free_attempts,
            account_base_delay: Duration::from_millis(d.account_base_delay_ms),
            account_max_delay: Duration::from_secs(d.account_max_delay_secs),
        }
    }
}

impl Default for LoginLimits {
    /// The values in the built-in `defaults.toml`.
    fn default() -> Self {
        crate::AuthSettings::default().login
    }
}

struct Entry {
    /// Every failure from this client, whatever account it was against; this sets the wait.
    failures: u32,
    /// The same failures per account name, so a success forgives only the ones against that
    /// account. Signing in to your own account must not reset guesses against someone else's.
    by_account: HashMap<String, u32>,
    blocked_until: Instant,
    last: Instant,
}

struct Account {
    failures: u32,
    /// When the next attempt may be checked. Parallel attempts each push it further, so they are
    /// checked one hold apart instead of all at once.
    next_check: Instant,
    last: Instant,
}

/// Addresses remembered per account as having signed in to it. A few cover a home, a phone and a
/// workplace; the oldest is forgotten first. Only a right password adds one, so made-up names
/// can't grow this.
const MAX_OWNER_ADDRESSES: usize = 8;

/// Account names tracked per client. Failures beyond this still count toward the wait; they just
/// can't be forgiven, which only matters to a client trying many names.
const MAX_ACCOUNTS_PER_CLIENT: usize = 32;

fn account_key(account: &str) -> String {
    account.trim().to_lowercase()
}

pub(crate) struct Limiter {
    limits: LoginLimits,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    clients: HashMap<IpAddr, Entry>,
    accounts: HashMap<String, Account>,
    /// Addresses (bucketed like clients) that gave the right password for an account.
    owners: HashMap<String, Vec<IpAddr>>,
}

impl Limiter {
    pub(crate) fn new(limits: LoginLimits) -> Self {
        Self {
            limits,
            state: Mutex::new(State::default()),
        }
    }

    /// Records a password attempt from `client` against `account`. `Ok` holds how long to wait
    /// before checking the password; `Err` says how long the client must wait before trying, and
    /// the attempt is not counted.
    pub(crate) fn attempt(
        &self,
        client: IpAddr,
        account: &str,
        now: Instant,
    ) -> Result<Duration, Duration> {
        let client = bucket(client);
        let account = account_key(account);
        let mut state = self.state.lock().expect("limiter lock");
        let State {
            clients,
            accounts,
            owners,
        } = &mut *state;
        let entry = self.client_entry(clients, client, now);
        if entry.blocked_until > now {
            return Err(entry.blocked_until - now);
        }
        let hold = if is_owner(owners, &account, client) {
            Duration::ZERO
        } else {
            self.hold(accounts, &account, now)?
        };
        if let Some(count) = entry.by_account.get_mut(&account) {
            *count = count.saturating_add(1);
        } else if entry.by_account.len() < MAX_ACCOUNTS_PER_CLIENT {
            entry.by_account.insert(account, 1);
        }
        self.count_failure(entry, now);
        Ok(hold)
    }

    /// How long `client` must wait before any credential of theirs is looked at, if at all.
    pub(crate) fn blocked(&self, client: IpAddr, now: Instant) -> Option<Duration> {
        let client = bucket(client);
        let state = self.state.lock().expect("limiter lock");
        let entry = state.clients.get(&client)?;
        (entry.blocked_until > now && now.duration_since(entry.last) < self.limits.forget_after)
            .then(|| entry.blocked_until - now)
    }

    /// An API key or session token from `client` matched nothing. Counted after the lookup
    /// rather than before it, so a client's own parallel requests with a good key never trip
    /// the limit; keys and tokens are long enough that the few extra guesses a burst gets don't
    /// matter.
    pub(crate) fn lookup_failed(&self, client: IpAddr, now: Instant) {
        let client = bucket(client);
        let mut state = self.state.lock().expect("limiter lock");
        let entry = self.client_entry(&mut state.clients, client, now);
        self.count_failure(entry, now);
    }

    /// The password for `account` was right: failures against that account are forgiven, and
    /// `client` is no longer held or refused for it.
    pub(crate) fn succeeded(&self, client: IpAddr, account: &str, now: Instant) {
        self.forgive(client, account, u32::MAX, now);
        let client = bucket(client);
        let mut state = self.state.lock().expect("limiter lock");
        let known = state.owners.entry(account_key(account)).or_default();
        if !known.contains(&client) {
            if known.len() >= MAX_OWNER_ADDRESSES {
                known.remove(0);
            }
            known.push(client);
        }
    }

    /// The attempt never got checked (the server was busy), so it doesn't count.
    pub(crate) fn not_checked(&self, client: IpAddr, account: &str, now: Instant) {
        self.forgive(client, account, 1, now);
    }

    fn client_entry<'a>(
        &self,
        clients: &'a mut HashMap<IpAddr, Entry>,
        client: IpAddr,
        now: Instant,
    ) -> &'a mut Entry {
        if !clients.contains_key(&client) && clients.len() >= self.limits.max_clients {
            self.evict_clients(clients, now);
        }
        let entry = clients.entry(client).or_insert(Entry {
            failures: 0,
            by_account: HashMap::new(),
            blocked_until: now,
            last: now,
        });
        if now.duration_since(entry.last) >= self.limits.forget_after {
            entry.failures = 0;
            entry.by_account.clear();
            entry.blocked_until = now;
        }
        entry
    }

    fn count_failure(&self, entry: &mut Entry, now: Instant) {
        entry.failures = entry.failures.saturating_add(1);
        entry.last = now;
        if let Some(over) = entry.failures.checked_sub(self.limits.free_attempts)
            && over > 0
        {
            entry.blocked_until =
                now + doubled(self.limits.base_delay, over, self.limits.max_delay);
        }
    }

    /// Counts the attempt against the account name and returns how long it is held, or refuses
    /// it uncounted when the next free check is more than the longest hold away.
    fn hold(
        &self,
        accounts: &mut HashMap<String, Account>,
        account: &str,
        now: Instant,
    ) -> Result<Duration, Duration> {
        if !accounts.contains_key(account) && accounts.len() >= self.limits.max_clients {
            self.evict_accounts(accounts, now);
        }
        let entry = accounts.entry(account.to_owned()).or_insert(Account {
            failures: 0,
            next_check: now,
            last: now,
        });
        if now.duration_since(entry.last) >= self.limits.forget_after {
            entry.failures = 0;
            entry.next_check = now;
        }
        let failures = entry.failures.saturating_add(1);
        let Some(over) = failures
            .checked_sub(self.limits.account_free_attempts)
            .filter(|over| *over > 0)
        else {
            entry.failures = failures;
            entry.last = now;
            return Ok(Duration::ZERO);
        };
        let check_at = entry.next_check.max(now);
        let wait = check_at - now;
        if let Some(retry) = wait
            .checked_sub(self.limits.account_max_delay)
            .filter(|retry| !retry.is_zero())
        {
            return Err(retry);
        }
        entry.failures = failures;
        entry.last = now;
        entry.next_check = check_at
            + doubled(
                self.limits.account_base_delay,
                over,
                self.limits.account_max_delay,
            );
        Ok(wait)
    }

    fn forgive(&self, client: IpAddr, account: &str, up_to: u32, now: Instant) {
        let client = bucket(client);
        let account = account_key(account);
        let mut state = self.state.lock().expect("limiter lock");
        // Only the attempt that just ran is taken back from the account's budget: one right
        // password says nothing about the other guesses against that name. An owner's attempt
        // was never counted there.
        if !is_owner(&state.owners, &account, client)
            && let Some(entry) = state.accounts.get_mut(&account)
        {
            entry.failures = entry.failures.saturating_sub(1);
        }
        let clients = &mut state.clients;
        let Some(entry) = clients.get_mut(&client) else {
            return;
        };
        let Some(count) = entry.by_account.get_mut(&account) else {
            return;
        };
        let forgiven = (*count).min(up_to);
        *count -= forgiven;
        if *count == 0 {
            entry.by_account.remove(&account);
        }
        entry.failures = entry.failures.saturating_sub(forgiven);
        if entry.failures <= self.limits.free_attempts {
            entry.blocked_until = now;
        }
        if entry.failures == 0 {
            clients.remove(&client);
        }
    }

    fn evict_clients(&self, clients: &mut HashMap<IpAddr, Entry>, now: Instant) {
        clients.retain(|_, e| {
            now.duration_since(e.last) < self.limits.forget_after || e.blocked_until > now
        });
        if clients.len() >= self.limits.max_clients
            && let Some(oldest) = clients
                .iter()
                .min_by_key(|(_, e)| e.last)
                .map(|(ip, _)| *ip)
        {
            clients.remove(&oldest);
        }
    }

    /// Drops the name with the fewest failures, so flooding made-up names can't push out the
    /// count for a name under attack.
    fn evict_accounts(&self, accounts: &mut HashMap<String, Account>, now: Instant) {
        accounts.retain(|_, a| now.duration_since(a.last) < self.limits.forget_after);
        if accounts.len() >= self.limits.max_clients
            && let Some(least) = accounts
                .iter()
                .min_by_key(|(_, a)| (a.failures, a.last))
                .map(|(name, _)| name.clone())
        {
            accounts.remove(&least);
        }
    }
}

fn is_owner(owners: &HashMap<String, Vec<IpAddr>>, account: &str, client: IpAddr) -> bool {
    owners
        .get(account)
        .is_some_and(|known| known.contains(&client))
}

/// `base` doubled for every failure past the first one over the allowance, up to `max`.
fn doubled(base: Duration, over: u32, max: Duration) -> Duration {
    base.saturating_mul(2u32.saturating_pow(over - 1)).min(max)
}

/// One IPv6 host usually owns a whole /64, so it counts as one client.
fn bucket(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                IpAddr::V4(v4)
            } else {
                let s = v6.segments();
                IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter() -> Limiter {
        Limiter::new(LoginLimits {
            free_attempts: 2,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(4),
            forget_after: Duration::from_secs(100),
            max_clients: 3,
            // High enough that the per-address tests never reach it.
            account_free_attempts: 1000,
            account_base_delay: Duration::from_secs(1),
            account_max_delay: Duration::from_secs(8),
        })
    }

    fn account_limiter() -> Limiter {
        Limiter::new(LoginLimits {
            free_attempts: 1000,
            account_free_attempts: 2,
            ..limiter().limits
        })
    }

    fn address(i: u32) -> IpAddr {
        IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i))
    }

    const A: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 1));
    const B: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 2));

    #[test]
    fn waits_double_after_the_free_attempts_up_to_the_cap() {
        let l = limiter();
        let t = Instant::now();
        assert!(l.attempt(A, "u", t).is_ok());
        assert!(l.attempt(A, "u", t).is_ok());
        assert!(
            l.attempt(A, "u", t).is_ok(),
            "third attempt runs, then waits"
        );
        assert_eq!(l.attempt(A, "u", t), Err(Duration::from_secs(1)));
        let t = t + Duration::from_secs(1);
        assert!(l.attempt(A, "u", t).is_ok());
        assert_eq!(l.attempt(A, "u", t), Err(Duration::from_secs(2)));
        let t = t + Duration::from_secs(2);
        assert!(l.attempt(A, "u", t).is_ok());
        let t = t + Duration::from_secs(4);
        assert!(l.attempt(A, "u", t).is_ok());
        assert_eq!(l.attempt(A, "u", t), Err(Duration::from_secs(4)), "capped");
        assert!(
            l.attempt(B, "u", t).is_ok(),
            "other clients are not affected"
        );
    }

    #[test]
    fn success_and_time_forgive() {
        let l = limiter();
        let t = Instant::now();
        for _ in 0..3 {
            l.attempt(A, "u", t).unwrap();
        }
        assert!(l.attempt(A, "u", t).is_err());
        l.succeeded(A, "u", t);
        assert!(l.attempt(A, "u", t).is_ok());

        for _ in 0..3 {
            l.attempt(B, "u", t).unwrap();
        }
        assert!(l.attempt(B, "u", t).is_err());
        assert!(l.attempt(B, "u", t + Duration::from_secs(100)).is_ok());
    }

    #[test]
    fn signing_in_to_one_account_does_not_forgive_guesses_at_another() {
        let l = limiter();
        let t = Instant::now();
        l.attempt(A, "victim", t).unwrap();
        l.attempt(A, "victim", t).unwrap();
        l.attempt(A, "mine", t).unwrap();
        l.succeeded(A, "MINE ", t);
        l.attempt(A, "victim", t).unwrap();
        assert!(
            l.attempt(A, "victim", t).is_err(),
            "the two victim guesses still count"
        );
    }

    #[test]
    fn unchecked_attempts_do_not_count() {
        let l = limiter();
        let t = Instant::now();
        for _ in 0..3 {
            l.attempt(A, "u", t).unwrap();
        }
        l.not_checked(A, "u", t);
        assert!(l.attempt(A, "u", t).is_ok(), "back under the free attempts");
    }

    #[test]
    fn ipv6_counts_per_64_and_memory_is_bounded() {
        let l = limiter();
        let t = Instant::now();
        let one: IpAddr = "2001:db8::1".parse().unwrap();
        let same_net: IpAddr = "2001:db8::ffff".parse().unwrap();
        for _ in 0..3 {
            l.attempt(one, "u", t).unwrap();
        }
        assert!(l.attempt(same_net, "u", t).is_err());

        for i in 0..10u8 {
            let _ = l.attempt(IpAddr::V4(std::net::Ipv4Addr::new(10, 1, 0, i)), "u", t);
        }
        assert!(l.state.lock().unwrap().clients.len() <= 3);
    }

    #[test]
    fn guesses_at_one_account_from_many_addresses_are_held_then_refused() {
        let l = account_limiter();
        let t = Instant::now();
        assert_eq!(l.attempt(address(1), "Admin", t), Ok(Duration::ZERO));
        assert_eq!(l.attempt(address(2), "admin ", t), Ok(Duration::ZERO));
        // Past the budget, attempts arriving together are checked one growing hold apart.
        assert_eq!(l.attempt(address(3), "admin", t), Ok(Duration::ZERO));
        assert_eq!(
            l.attempt(address(4), "admin", t),
            Ok(Duration::from_secs(1))
        );
        assert_eq!(
            l.attempt(address(5), "admin", t),
            Ok(Duration::from_secs(3))
        );
        assert_eq!(
            l.attempt(address(6), "admin", t),
            Ok(Duration::from_secs(7))
        );
        // The next check would be 15 s out, past the 8 s cap: refused, until a slot is in reach.
        for i in 7..20 {
            assert_eq!(
                l.attempt(address(i), "admin", t),
                Err(Duration::from_secs(7)),
                "refused attempts are not counted, so the queue stops growing"
            );
        }
        assert_eq!(
            l.attempt(address(20), "admin", t + Duration::from_secs(7)),
            Ok(Duration::from_secs(8)),
            "the rate stays one check per hold, however many addresses ask"
        );
        assert_eq!(
            l.attempt(address(30), "someone-else", t),
            Ok(Duration::ZERO),
            "other accounts are not affected"
        );
        let later = t + Duration::from_secs(200);
        assert_eq!(
            l.attempt(address(31), "admin", later),
            Ok(Duration::ZERO),
            "a quiet account starts over"
        );
    }

    #[test]
    fn an_address_that_signed_in_before_is_neither_held_nor_refused() {
        let l = account_limiter();
        let t = Instant::now();
        let owner = address(1);
        l.attempt(owner, "admin", t).unwrap();
        l.succeeded(owner, "admin", t);
        for i in 2..20 {
            let _ = l.attempt(address(i), "admin", t);
        }
        assert!(l.attempt(address(50), "admin", t).is_err());
        assert_eq!(
            l.attempt(owner, "ADMIN", t),
            Ok(Duration::ZERO),
            "the owner's own address gets through during an attack"
        );
        assert!(
            l.attempt(owner, "someone-else", t).is_ok(),
            "only for the account it signed in to"
        );
    }

    #[test]
    fn a_right_password_takes_back_only_its_own_attempt_from_the_account() {
        let l = account_limiter();
        let t = Instant::now();
        l.attempt(address(1), "admin", t).unwrap();
        l.attempt(address(2), "admin", t).unwrap();
        l.succeeded(address(2), "admin", t);
        assert_eq!(
            l.attempt(address(3), "admin", t),
            Ok(Duration::ZERO),
            "the owner's own sign-in doesn't use up the budget"
        );
        l.attempt(address(4), "admin", t).unwrap();
        assert!(
            l.attempt(address(5), "admin", t).unwrap() > Duration::ZERO,
            "the guess before it still counts"
        );
    }

    #[test]
    fn made_up_names_cannot_push_out_an_account_under_attack() {
        let l = account_limiter();
        let t = Instant::now();
        for i in 0..4 {
            l.attempt(address(i), "admin", t).unwrap();
        }
        for i in 0..10 {
            l.attempt(address(100 + i), &format!("nobody{i}"), t)
                .unwrap();
        }
        assert!(l.state.lock().unwrap().accounts.len() <= 3);
        assert!(l.attempt(address(50), "admin", t).unwrap() > Duration::ZERO);
    }
}
