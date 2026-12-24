"""Starts the lanes' Python stand-ins (see dash_rig.stand_in). For selftests only: a counted run on them is VOID."""


def main(kind, argv):
    if kind == "fake":
        import standin_fake as m
    elif kind == "dash":
        import standin_dash as m
    else:
        import standin_lab as m
    m.main(argv)
