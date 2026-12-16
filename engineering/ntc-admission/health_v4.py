"""Detached native-health model: no renderer connection or external authentication."""
from threading import Lock
from dataclasses import dataclass
from core import Live, Original, Decision, Mode, digest, uint
from gate import typed, decide_checked

MAX=(1<<64)-1

@dataclass(frozen=True,eq=False)
class Incarnation:
    epoch: int

class HealthAuthority:
    """Verifier-owned, single live device slot, epochs globally monotonic.

    Calls to recreate/confirm_original/observe are from a trusted native
    adapter in a future implementation, never from candidate input. Mock
    tokens are object identities, not cryptographic or native attestations.
    """
    def __init__(self):
        self._lock=Lock()
        self._epoch=0
        self._incarnation=None
        self._device_hash=self._device=self._fence=None
        self._removed=False
        self._original=self._stamp=None
        self._version=0

    def recreate(self, device_hash, epoch, device, fence):
        with self._lock:
            if (not digest(device_hash) or not uint(epoch,self._epoch+1) or
                device is None or fence is None or device is self._device or fence is self._fence):
                return None
            self._epoch,self._device_hash,self._device,self._fence=epoch,device_hash,device,fence
            self._removed=False
            self._original=self._stamp=None
            self._version+=1
            self._incarnation=Incarnation(epoch)
            return self._incarnation

    def _current(self,incarnation):
        return (type(incarnation) is Incarnation and incarnation is self._incarnation
                and incarnation.epoch==self._epoch)

    def observe(self,incarnation,device,fence,completed,*,removed=False):
        """Deliver a native observation stamped at capture, never resolve by handle.
        
        A trusted adapter captures this incarnation before starting async I/O
        and returns this same object, not whatever is current at delivery."""
        with self._lock:
            if (type(removed) is not bool or not self._current(incarnation)
                or device is not self._device or fence is not self._fence):
                return False
            if removed or (type(completed) is int and completed==MAX):
                self._removed=True
                self._original=self._stamp=None
                self._version+=1
                return True
            return uint(completed) and not self._removed

    def confirm_original(self,incarnation,device,fence,original,stamp):
        """Adapter attests current device health AND live rebound BCn resource."""
        with self._lock:
            if (not self._current(incarnation) or device is not self._device or fence is not self._fence
                or self._removed or not uint(stamp) or
                (self._stamp is not None and stamp<self._stamp) or type(original) is not Original or
                original.handle is None or not typed(original.binding) or
                original.binding.epoch!=self._epoch or original.binding.device!=self._device_hash):
                return False
            self._original,self._stamp=original,stamp
            self._version+=1
            return True

    def ticket(self,l,incarnation):
        with self._lock:
            if (not self._current(incarnation) or type(l) is not Live or not typed(l.binding) or not uint(l.now) or
                self._removed or self._original is None or l.original is not self._original or
                l.now!=self._stamp or l.binding.device!=self._device_hash or l.binding.epoch!=self._epoch):
                return None
            return self._version

def decide_with_health(l,r,issuer,lookup,health,incarnation):
    if type(health) is not HealthAuthority:
        return Decision(Mode.NONE,None,'native_health_unknown')
    t=health.ticket(l,incarnation)
    if t is None:
        return Decision(Mode.NONE,None,'native_health_unknown_removed_or_original_unbound')
    # Candidate fence is not a device-health authority. Core may return exact
    # BCn for invalid candidate completion only while health is independently proved.
    out=decide_checked(l,r,issuer,lookup)
    if health.ticket(l,incarnation)!=t:
        return Decision(Mode.NONE,None,'health_changed_during_decision')
    return out
