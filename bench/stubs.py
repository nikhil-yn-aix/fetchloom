"""stand-ins that tests share for the parts of the lab a whole run uses to isolate itself and clean up."""
import contextlib
from unittest import mock

import lab


@contextlib.contextmanager
def isolated_run():
    """a run's private hosts file and its cleanup guard stood in, so a test touches neither the machine nor the link."""
    with mock.patch.object(lab, "private_hosts"), \
         mock.patch.object(lab, "guarded", side_effect=lambda folders: contextlib.nullcontext()):
        yield
