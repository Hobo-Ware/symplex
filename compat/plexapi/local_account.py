"""pytest plugin: stands in for the plex.tv account the suite expects in its signed-in mode."""
import sys


class LocalAccount:
    authenticationToken = "symplex-local-test"
    subscriptionActive = False

    def __init__(self, *args, **kwargs):
        pass


def pytest_collection_modifyitems(session, config, items):
    sys.modules["tests.conftest"].MyPlexAccount = LocalAccount
